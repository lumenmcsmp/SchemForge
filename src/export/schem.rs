//! Sponge Schematic v3 (`.schem`) — WorldEdit / FAWE / Litematica-compatible.

use anyhow::{bail, Result};

use crate::nbt::{self, compound, s, Tag};
use crate::world::Grid;

fn push_varint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7F) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

pub fn encode(grid: &Grid, name: &str, data_version: i32) -> Result<Vec<u8>> {
    let [sx, sy, sz] = grid.size;
    if sx > 65535 || sy > 65535 || sz > 65535 {
        bail!("schematic too large for Sponge format ({sx}x{sy}x{sz})");
    }
    let mut data = Vec::with_capacity(grid.data.len());
    for &i in &grid.data {
        push_varint(&mut data, i);
    }
    let palette = Tag::Compound(grid.palette.iter().enumerate().map(|(i, st)| (st.clone(), Tag::Int(i as i32))).collect());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let schematic = compound(vec![
        ("Version", Tag::Int(3)),
        ("DataVersion", Tag::Int(data_version)),
        ("Metadata", compound(vec![("Name", s(name)), ("Date", Tag::Long(now)), ("Author", s("SchemForge"))])),
        ("Width", Tag::Short(sx as i16)),
        ("Height", Tag::Short(sy as i16)),
        ("Length", Tag::Short(sz as i16)),
        ("Offset", Tag::IntArray(vec![0, 0, 0])),
        ("Blocks", compound(vec![("Palette", palette), ("Data", Tag::ByteArray(data))])),
    ]);
    nbt::gzip(&nbt::to_bytes("", &compound(vec![("Schematic", schematic)])))
}

pub fn decode_blocks(bytes: &[u8]) -> Result<(Vec<u32>, usize)> {
    let (_, root) = nbt::from_bytes(&nbt::gunzip(bytes)?)?;
    let sch = root.get("Schematic").unwrap();
    let Some(Tag::ByteArray(raw)) = sch.get("Blocks").and_then(|b| b.get("Data")) else { bail!("no data") };
    let (mut out, mut cur, mut shift) = (Vec::new(), 0u32, 0);
    for &b in raw {
        cur |= ((b & 0x7F) as u32) << shift;
        if b & 0x80 == 0 {
            out.push(cur);
            cur = 0;
            shift = 0;
        } else {
            shift += 7;
        }
    }
    let Some(Tag::Compound(p)) = sch.get("Blocks").and_then(|b| b.get("Palette")) else { bail!("no palette") };
    Ok((out, p.len()))
}
