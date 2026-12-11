//! Litematica (`.litematic`, version 6) — one region, tightly bit-packed block states.

use anyhow::Result;

use crate::block::split;
use crate::nbt::{self, compound, s, Tag};
use crate::world::Grid;

fn xyz(x: i32, y: i32, z: i32) -> Tag {
    compound(vec![("x", Tag::Int(x)), ("y", Tag::Int(y)), ("z", Tag::Int(z))])
}

pub fn bits_for(palette_len: usize) -> usize {
    ((usize::BITS - (palette_len.max(2) - 1).leading_zeros()) as usize).max(2)
}

/// Packs values `bits` wide, spanning long boundaries (Litematica's non-padded layout).
pub fn pack(values: &[u32], bits: usize) -> Vec<i64> {
    let mut longs = vec![0u64; (values.len() * bits).div_ceil(64)];
    for (i, &v) in values.iter().enumerate() {
        let start = i * bits;
        let (word, off) = (start >> 6, start & 63);
        longs[word] |= (v as u64) << off;
        if off + bits > 64 {
            longs[word + 1] |= (v as u64) >> (64 - off);
        }
    }
    longs.into_iter().map(|l| l as i64).collect()
}

pub fn unpack(longs: &[i64], bits: usize, count: usize) -> Vec<u32> {
    let mask = (1u64 << bits) - 1;
    (0..count)
        .map(|i| {
            let start = i * bits;
            let (word, off) = (start >> 6, start & 63);
            let mut v = (longs[word] as u64) >> off;
            if off + bits > 64 {
                v |= (longs[word + 1] as u64) << (64 - off);
            }
            (v & mask) as u32
        })
        .collect()
}

pub fn encode(grid: &Grid, name: &str, description: &str, data_version: i32) -> Result<Vec<u8>> {
    let [sx, sy, sz] = grid.size.map(|v| v as i32);
    let palette: Vec<Tag> = grid
        .palette
        .iter()
        .map(|st| {
            let (id, props) = split(st);
            let mut items = vec![("Name", s(id))];
            if !props.is_empty() {
                let p = Tag::Compound(props.iter().map(|(k, v)| (k.to_string(), s(v))).collect());
                items.push(("Properties", p));
            }
            compound(items)
        })
        .collect();
    let packed = pack(&grid.data, bits_for(grid.palette.len()));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let region = compound(vec![
        ("Position", xyz(0, 0, 0)),
        ("Size", xyz(sx, sy, sz)),
        ("BlockStatePalette", Tag::List(palette)),
        ("BlockStates", Tag::LongArray(packed)),
        ("TileEntities", Tag::List(vec![])),
        ("Entities", Tag::List(vec![])),
        ("PendingBlockTicks", Tag::List(vec![])),
        ("PendingFluidTicks", Tag::List(vec![])),
    ]);
    let root = compound(vec![
        ("MinecraftDataVersion", Tag::Int(data_version)),
        ("Version", Tag::Int(6)),
        ("SubVersion", Tag::Int(1)),
        (
            "Metadata",
            compound(vec![
                ("Name", s(name)),
                ("Author", s("SchemForge")),
                ("Description", s(description)),
                ("RegionCount", Tag::Int(1)),
                ("TimeCreated", Tag::Long(now)),
                ("TimeModified", Tag::Long(now)),
                ("EnclosingSize", xyz(sx, sy, sz)),
                ("TotalBlocks", Tag::Int(grid.block_count() as i32)),
                ("TotalVolume", Tag::Int(grid.volume() as i32)),
            ]),
        ),
        ("Regions", compound(vec![(name, region)])),
    ]);
    nbt::gzip(&nbt::to_bytes("", &root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_roundtrip_across_word_boundaries() {
        for palette_len in [2usize, 3, 5, 17, 300] {
            let bits = bits_for(palette_len);
            let vals: Vec<u32> = (0..1000u32).map(|i| (i * 7 + 3) % palette_len as u32).collect();
            assert_eq!(unpack(&pack(&vals, bits), bits, vals.len()), vals, "palette {palette_len}");
        }
        assert_eq!(bits_for(2), 2);
        assert_eq!(bits_for(5), 3);
        assert_eq!(bits_for(17), 5);
    }
}
