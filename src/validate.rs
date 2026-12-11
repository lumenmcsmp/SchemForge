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
        // Report each floating cluster with its plan-coordinate bounding box so a model can fix it.
        let mut comp = 0;
        for y0 in 0..sy {
            for z0 in 0..sz {
                for x0 in 0..sx {
                    let i0 = idx(x0, y0, z0);
                    if g.data[i0] == 0 || seen[i0] {
                        continue;
                    }
                    seen[i0] = true;
                    let (mut lo, mut hi, mut n) = ([x0, y0, z0], [x0, y0, z0], 0usize);
                    let name = crate::block::base_id(&g.palette[g.data[i0] as usize]).to_string();
                    let mut st = vec![(x0, y0, z0)];
                    while let Some((x, y, z)) = st.pop() {
                        n += 1;
                        for (i, v) in [x, y, z].into_iter().enumerate() {
                            lo[i] = lo[i].min(v);
                            hi[i] = hi[i].max(v);
                        }
                        let mut nb = Vec::with_capacity(6);
                        if x > 0 { nb.push((x - 1, y, z)) }
                        if x + 1 < sx { nb.push((x + 1, y, z)) }
                        if y > 0 { nb.push((x, y - 1, z)) }
                        if y + 1 < sy { nb.push((x, y + 1, z)) }
                        if z > 0 { nb.push((x, y, z - 1)) }
                        if z + 1 < sz { nb.push((x, y, z + 1)) }
                        for (nx, ny, nz) in nb {
                            let j = idx(nx, ny, nz);
                            if g.data[j] != 0 && !seen[j] {
                                seen[j] = true;
                                st.push((nx, ny, nz));
                            }
                        }
                    }
                    comp += 1;
                    if comp <= 5 {
                        let o = g.origin;
                        r.warnings.push(format!(
                            "  floating cluster: {n} blocks (e.g. {name}) spanning x {}..{}, y {}..{}, z {}..{} — attach it to the structure or extend supports down",
                            lo[0] as i32 + o[0], hi[0] as i32 + o[0], lo[1] as i32 + o[1], hi[1] as i32 + o[1],
                            lo[2] as i32 + o[2], hi[2] as i32 + o[2]
                        ));
                    }
                }
            }
        }
    }

    // Placement physics for a few common pop-off blocks.
    let mut found: [Vec<[i32; 3]>; 4] = Default::default();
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
                            if !above { found[1].push([x as i32, y as i32, z as i32]) }
                        } else if !below {
                            found[0].push([x as i32, y as i32, z as i32])
                        }
                    }
                    "minecraft:torch" | "minecraft:soul_torch" if !below => found[2].push([x as i32, y as i32, z as i32]),
                    b if b.ends_with("_door") && has("half", "lower") && !below => found[3].push([x as i32, y as i32, z as i32]),
                    _ => {}
                }
            }
        }
    }
    let msgs = [
        "standing lanterns with no block below",
        "hanging lanterns with no block above",
        "torches with no block below",
        "doors with no block below",
    ];
    for (list, msg) in found.iter().zip(msgs) {
        if !list.is_empty() {
            let at: Vec<String> = list
                .iter()
                .take(6)
                .map(|p| format!("({},{},{})", p[0] + g.origin[0], p[1] + g.origin[1], p[2] + g.origin[2]))
                .collect();
            r.warnings.push(format!("{} {msg} at {}{}", list.len(), at.join(" "), if list.len() > 6 { " …" } else { "" }));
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
        assert_eq!(r.warnings.len(), 4); // summary + 2 clusters + lantern
        assert!(r.warnings.iter().any(|w| w.contains("y 5..5")));
    }
}
