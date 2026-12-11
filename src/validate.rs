//! Cheap structural sanity checks on a compiled grid.

use crate::block::{base_id, split};
use crate::world::Grid;

#[derive(Debug, Default)]
pub struct Report {
    /// Blocks not face-connected to the lowest layer.
    pub floating_blocks: usize,
    pub warnings: Vec<String>,
}

pub fn validate(g: &Grid) -> Report {
    let [sx, sy, sz] = g.size;
    let idx = |x: usize, y: usize, z: usize| y * sx * sz + z * sx + x;
    let mut r = Report::default();

    // Connectivity from the lowest layer.
    let mut seen = vec![false; g.data.len()];
    let mut stack: Vec<(usize, usize, usize)> = Vec::new();
    for z in 0..sz {
        for x in 0..sx {
            if g.data[idx(x, 0, z)] != 0 {
                seen[idx(x, 0, z)] = true;
                stack.push((x, 0, z));
            }
        }
    }
    while let Some((x, y, z)) = stack.pop() {
        let mut visit = |nx: usize, ny: usize, nz: usize| {
            let i = idx(nx, ny, nz);
            if g.data[i] != 0 && !seen[i] {
                seen[i] = true;
                stack.push((nx, ny, nz));
            }
        };
        if x > 0 { visit(x - 1, y, z) }
        if x + 1 < sx { visit(x + 1, y, z) }
        if y > 0 { visit(x, y - 1, z) }
        if y + 1 < sy { visit(x, y + 1, z) }
        if z > 0 { visit(x, y, z - 1) }
        if z + 1 < sz { visit(x, y, z + 1) }
    }
    r.floating_blocks = g.data.iter().zip(&seen).filter(|(&b, &s)| b != 0 && !s).count();
    if r.floating_blocks > 0 {
        r.warnings.push(format!("{} blocks are not connected to the ground layer (floating)", r.floating_blocks));
    }

    // Placement physics for a few common pop-off blocks.
    let (mut lantern_below, mut lantern_above, mut unsupported_door, mut torch_below) = (0, 0, 0, 0);
    for y in 0..sy {
        for z in 0..sz {
            for x in 0..sx {
                let id = g.data[idx(x, y, z)];
                if id == 0 {
                    continue;
                }
                let state = &g.palette[id as usize];
                let base = base_id(state);
                let below = y > 0 && g.data[idx(x, y - 1, z)] != 0;
                let above = y + 1 < sy && g.data[idx(x, y + 1, z)] != 0;
                let props = split(state).1;
                let has = |k: &str, v: &str| props.iter().any(|&(a, b)| a == k && b == v);
                match base {
                    "minecraft:lantern" | "minecraft:soul_lantern" => {
                        if has("hanging", "true") {
                            if !above { lantern_above += 1 }
                        } else if !below {
                            lantern_below += 1
                        }
                    }
                    "minecraft:torch" | "minecraft:soul_torch" if !below => torch_below += 1,
                    b if b.ends_with("_door") && has("half", "lower") && !below => unsupported_door += 1,
                    _ => {}
                }
            }
        }
    }
    for (n, msg) in [
        (lantern_below, "standing lanterns with no block below"),
        (lantern_above, "hanging lanterns with no block above"),
        (torch_below, "torches with no block below"),
        (unsupported_door, "doors with no block below"),
    ] {
        if n > 0 {
            r.warnings.push(format!("{n} {msg}"));
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Plan;
    use crate::world::{Limits, World};

    #[test]
    fn detects_floating_and_lanterns() {
        let p = Plan::from_text(
            r#"{"ops":[{"type":"box","block":"stone","x1":0,"y1":0,"z1":0,"x2":2,"y2":0,"z2":2},
            {"type":"set","block":"stone","x":1,"y":5,"z":1},
            {"type":"set","block":"minecraft:lantern","x":0,"y":3,"z":0}]}"#,
        )
        .unwrap();
        let g = World::compile(&p, Limits::default()).into_grid().unwrap();
        let r = validate(&g);
        assert_eq!(r.floating_blocks, 2);
        assert_eq!(r.warnings.len(), 2);
    }
}
