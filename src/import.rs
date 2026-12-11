//! Read `.schem` (Sponge v2/v3) and `.litematic` files back into a [`Grid`] (used by the viewer).

use anyhow::{bail, Context, Result};

use crate::export::litematic;
use crate::nbt::{self, Tag};
use crate::world::Grid;

fn int(t: Option<&Tag>) -> Option<i64> {
    match t? {
        Tag::Byte(v) => Some(*v as i64),
        Tag::Short(v) => Some(*v as i64),
        Tag::Int(v) => Some(*v as i64),
        Tag::Long(v) => Some(*v),
        _ => None,
    }
}

pub fn from_schem(bytes: &[u8]) -> Result<Grid> {
    let (_, root) = nbt::from_bytes(&nbt::gunzip(bytes)?)?;
    let sch = root.get("Schematic").unwrap_or(&root);
    let w = int(sch.get("Width")).context("no Width")? as usize;
    let h = int(sch.get("Height")).context("no Height")? as usize;
    let l = int(sch.get("Length")).context("no Length")? as usize;
    // v3 nests under Blocks; v2 has Palette/BlockData at the top level.
    let (pal, data) = match sch.get("Blocks") {
        Some(b) => (b.get("Palette"), b.get("Data")),
        None => (sch.get("Palette"), sch.get("BlockData")),
    };
    let Some(Tag::Compound(pal)) = pal else { bail!("no palette") };
    let Some(Tag::ByteArray(raw)) = data else { bail!("no block data") };
    let mut palette = vec![String::new(); pal.len()];
    for (name, id) in pal {
        let Tag::Int(i) = id else { bail!("bad palette entry") };
        *palette.get_mut(*i as usize).context("palette index out of range")? = name.clone();
    }
    let (mut data, mut cur, mut shift) = (Vec::with_capacity(w * h * l), 0u32, 0);
    for &b in raw {
        cur |= ((b & 0x7F) as u32) << shift;
        if b & 0x80 == 0 {
            data.push(cur);
            cur = 0;
            shift = 0;
        } else {
            shift += 7;
        }
    }
    if data.len() != w * h * l {
        bail!("block data length {} != {w}x{h}x{l}", data.len());
    }
    Ok(normalise(Grid { origin: [0, 0, 0], size: [w, h, l], palette, data }))
}

pub fn from_litematic(bytes: &[u8]) -> Result<Grid> {
    let (_, root) = nbt::from_bytes(&nbt::gunzip(bytes)?)?;
    let Some(Tag::Compound(regions)) = root.get("Regions") else { bail!("no regions") };
    let region = &regions.first().context("empty region list")?.1;
    let size = |k: &str| int(region.get("Size").and_then(|s| s.get(k))).map(|v| v.unsigned_abs() as usize);
    let (w, h, l) = (size("x").context("size")?, size("y").context("size")?, size("z").context("size")?);
    let Some(Tag::List(pal)) = region.get("BlockStatePalette") else { bail!("no palette") };
    let Some(Tag::LongArray(longs)) = region.get("BlockStates") else { bail!("no block states") };
    let palette: Vec<String> = pal
        .iter()
        .map(|p| {
            let Some(Tag::Str(name)) = p.get("Name") else { return "minecraft:air".to_string() };
            match p.get("Properties") {
                Some(Tag::Compound(props)) if !props.is_empty() => {
                    let body: Vec<String> =
                        props.iter().filter_map(|(k, v)| if let Tag::Str(v) = v { Some(format!("{k}={v}")) } else { None }).collect();
                    format!("{name}[{}]", body.join(","))
                }
                _ => name.clone(),
            }
        })
        .collect();
    let data = litematic::unpack(longs, litematic::bits_for(palette.len()), w * h * l);
    Ok(normalise(Grid { origin: [0, 0, 0], size: [w, h, l], palette, data }))
}

/// Ensures `palette[0]` is air (the rest of the code assumes it) by remapping if necessary.
fn normalise(mut g: Grid) -> Grid {
    if g.palette.first().is_some_and(|p| crate::block::is_air(p)) {
        return g;
    }
    let air = g.palette.iter().position(|p| crate::block::is_air(p));
    let mut remap: Vec<u32> = (0..g.palette.len() as u32).map(|i| i + 1).collect();
    g.palette.insert(0, "minecraft:air".into());
    if let Some(a) = air {
        remap[a] = 0;
    }
    for v in g.data.iter_mut() {
        *v = remap[*v as usize];
    }
    g
}

pub fn load(path: &std::path::Path) -> Result<(String, Grid)> {
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "build".into());
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let grid = match path.extension().and_then(|e| e.to_str()) {
        Some("schem") => from_schem(&bytes)?,
        Some("litematic") => from_litematic(&bytes)?,
        Some("json") => {
            let plan = crate::plan::Plan::from_text(&String::from_utf8_lossy(&bytes))?;
            let w = crate::world::World::compile(&plan, crate::world::Limits::default());
            return Ok((plan.name.clone(), w.into_grid().context("plan produced no blocks")?));
        }
        other => bail!("unsupported file type {other:?} (use .schem, .litematic or a plan .json)"),
    };
    Ok((name, grid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::schem;
    use crate::plan::Plan;
    use crate::world::{Limits, World};

    #[test]
    fn exported_files_import_identically() {
        let plan = Plan::from_text(include_str!("../examples/cottage.json")).unwrap();
        let g = World::compile(&plan, Limits::default()).into_grid().unwrap();
        let a = from_schem(&schem::encode(&g, "t", 4189).unwrap()).unwrap();
        let b = from_litematic(&litematic::encode(&g, "t", "", 4189).unwrap()).unwrap();
        for imp in [a, b] {
            assert_eq!(imp.size, g.size);
            assert_eq!(imp.palette, g.palette);
            assert_eq!(imp.data, g.data);
        }
    }
}
