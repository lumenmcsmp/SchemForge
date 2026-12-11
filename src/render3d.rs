//! Textured isometric renderer: real block textures (from the user's client jar), partial-block shapes
//! (slabs, stairs, fences, panes, walls, carpets…), biome tints, plants, face shading and ambient occlusion.
//!
//! Camera: orthographic isometric from the (+x, +y, +z) corner, same projection as `preview::render`.
//! Each distinct block state is pre-rendered once into a small sprite by ray-casting its boxes along the view
//! direction (1,1,1); sprites are then painted back-to-front with per-pixel AO from the cell's neighbours.

use std::sync::Arc;

use image::{Rgb, RgbImage};

use crate::block::split;
use crate::textures::{Pack, Tex};
use crate::world::Grid;

const GRASS: [f32; 3] = [0.47, 0.75, 0.35];
const FOLIAGE: [f32; 3] = [0.42, 0.66, 0.27];
const WATER: [f32; 3] = [0.25, 0.46, 0.89];

#[derive(Clone)]
enum Paint {
    Tex(Arc<Tex>, [f32; 3]),
    Flat([u8; 3]),
}

#[derive(Clone)]
struct Face {
    paint: Paint,
    /// optional second texture composited on top (grass side overlay)
    overlay: Option<(Arc<Tex>, [f32; 3])>,
    alpha: f32,
}

#[derive(Clone)]
struct Part {
    lo: [f32; 3],
    hi: [f32; 3],
    top: Face,
    side: Face,
}

struct Look {
    parts: Vec<Part>,
    cross: Option<(Arc<Tex>, [f32; 3])>,
    opaque_cube: bool,
}

fn prop<'a>(props: &'a [(&str, &str)], k: &str) -> Option<&'a str> {
    props.iter().find(|(a, _)| *a == k).map(|(_, v)| *v)
}

fn strip_suffix_any<'a>(s: &'a str, sufs: &[&str]) -> &'a str {
    for x in sufs {
        if let Some(r) = s.strip_suffix(x) {
            return r;
        }
    }
    s
}

fn first_tex(pack: &Pack, names: &[String]) -> Option<Arc<Tex>> {
    names.iter().find_map(|n| pack.block(n))
}

const WOODS: &[&str] = &["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak", "bamboo", "crimson", "warped"];

/// (top, side) texture for a block id (namespace-less), following vanilla naming quirks.
fn cube_textures(pack: &Pack, id: &str) -> Option<(Arc<Tex>, Arc<Tex>)> {
    let mut s = id.strip_prefix("waxed_").unwrap_or(id).to_string();
    s = strip_suffix_any(&s, &["_stairs", "_slab", "_wall", "_fence_gate", "_fence", "_button", "_pressure_plate"]).to_string();
    if let Some(r) = s.strip_suffix("_wood") {
        s = format!("{r}_log");
    }
    if let Some(r) = s.strip_suffix("_hyphae") {
        s = format!("{r}_stem");
    }
    let mut variants = vec![s.clone(), format!("{s}s"), format!("{s}_block"), format!("{s}_planks")];
    if WOODS.contains(&s.as_str()) {
        variants.insert(0, format!("{s}_planks"));
    }
    match s.as_str() {
        "quartz" | "smooth_quartz" => variants.insert(0, "quartz_block".into()),
        "petrified_oak" => variants.insert(0, "oak_planks".into()),
        "purpur" => variants.insert(0, "purpur_block".into()),
        _ => {}
    }
    for v in &variants {
        let top = first_tex(pack, &[format!("{v}_top"), v.clone(), format!("{v}_side")]);
        let side = first_tex(pack, &[format!("{v}_side"), v.clone(), format!("{v}_top")]);
        if let (Some(t), Some(sd)) = (top.clone(), side.clone()) {
            return Some((t, sd));
        }
        if let Some(t) = top.or(side) {
            return Some((t.clone(), t));
        }
    }
    None
}

fn flat_face(id: &str) -> Face {
    Face { paint: Paint::Flat(crate::preview::color(id)), overlay: None, alpha: 1.0 }
}

fn tex_face(t: Arc<Tex>, tint: [f32; 3]) -> Face {
    Face { paint: Paint::Tex(t, tint), overlay: None, alpha: 1.0 }
}

fn is_plant(id: &str) -> bool {
    matches!(
        id,
        "short_grass" | "grass" | "tall_grass" | "fern" | "large_fern" | "dead_bush" | "dandelion" | "poppy" | "blue_orchid" | "allium" | "azure_bluet"
            | "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower" | "lily_of_the_valley" | "wither_rose"
            | "torchflower" | "brown_mushroom" | "red_mushroom" | "peony" | "lilac" | "rose_bush" | "sunflower" | "pitcher_plant" | "sugar_cane"
            | "sweet_berry_bush" | "bush" | "firefly_bush" | "short_dry_grass" | "tall_dry_grass" | "wildflowers" | "leaf_litter" | "pink_petals"
    ) || id.ends_with("_sapling")
        || id.ends_with("_tulip")
}

fn bx(lo: [f32; 3], hi: [f32; 3], top: &Face, side: &Face) -> Part {
    Part { lo, hi, top: top.clone(), side: side.clone() }
}

fn look(pack: Option<&Pack>, state: &str) -> Look {
    let (full_id, props) = split(state);
    let id = full_id.strip_prefix("minecraft:").unwrap_or(full_id);
    if crate::block::is_air(state) {
        return Look { parts: vec![], cross: None, opaque_cube: false };
    }
    let cube = |top: Face, side: Face| Look { parts: vec![bx([0.0; 3], [1.0; 3], &top, &side)], cross: None, opaque_cube: true };
    let Some(pack) = pack else {
        let f = flat_face(id);
        return cube(f.clone(), f);
    };

    // ---- plants: crossed quads ------------------------------------------------------------------
    if is_plant(id) {
        let half = prop(&props, "half");
        let name = match (id, half) {
            ("tall_grass" | "large_fern" | "peony" | "lilac" | "rose_bush" | "sunflower" | "pitcher_plant", Some("upper")) => format!("{id}_top"),
            ("tall_grass" | "large_fern" | "peony" | "lilac" | "rose_bush" | "sunflower" | "pitcher_plant", _) => format!("{id}_bottom"),
            ("grass", _) => "short_grass".to_string(),
            _ => id.to_string(),
        };
        let tint = if matches!(id, "short_grass" | "grass" | "tall_grass" | "fern" | "large_fern" | "sugar_cane") { GRASS } else { [1.0; 3] };
        if let Some(t) = pack.block(&name).or_else(|| pack.block(&format!("{id}_stem"))) {
            return Look { parts: vec![], cross: Some((t, tint)), opaque_cube: false };
        }
    }

    let alpha_for = |id: &str| if id == "water" { 0.72 } else { 1.0 };
    let mut parts: Vec<Part> = Vec::new();

    // ---- special blocks ---------------------------------------------------------------------------
    if id == "grass_block" {
        let top = tex_face(pack.block("grass_block_top").unwrap_or_else(|| pack.block("dirt").unwrap()), GRASS);
        let mut side = tex_face(pack.block("grass_block_side").or_else(|| pack.block("dirt")).unwrap(), [1.0; 3]);
        side.overlay = pack.block("grass_block_side_overlay").map(|t| (t, GRASS));
        return cube(top, side);
    }
    if id == "water" {
        if let Some(t) = pack.block("water_still") {
            let mut f = tex_face(t, WATER);
            f.alpha = alpha_for(id);
            let h = prop(&props, "level").and_then(|l| l.parse::<f32>().ok()).map_or(0.875, |l| if l == 0.0 { 0.875 } else { 0.8 - l * 0.08 });
            return Look { parts: vec![bx([0.0; 3], [1.0, h, 1.0], &f, &f)], cross: None, opaque_cube: false };
        }
    }
    let tint_of = |id: &str| -> [f32; 3] {
        if id.ends_with("_leaves") && !id.contains("azalea") && !id.contains("cherry") { FOLIAGE } else if id == "vine" || id == "lily_pad" { FOLIAGE } else { [1.0; 3] }
    };

    // ---- partial shapes -------------------------------------------------------------------------------
    let stem = strip_suffix_any(id.strip_prefix("waxed_").unwrap_or(id), &["_stairs", "_slab"]);
    let _ = stem;
    let make_faces = |name_id: &str| -> Option<(Face, Face)> {
        let (t, s) = cube_textures(pack, name_id)?;
        let tint = tint_of(name_id);
        Some((tex_face(t, tint), tex_face(s, tint)))
    };

    if id.ends_with("_slab") {
        let (top, side) = make_faces(id).unwrap_or_else(|| (flat_face(id), flat_face(id)));
        let (lo, hi) = match prop(&props, "type") {
            Some("top") => (0.5, 1.0),
            Some("double") => (0.0, 1.0),
            _ => (0.0, 0.5),
        };
        let full = lo == 0.0 && hi == 1.0;
        parts.push(bx([0.0, lo, 0.0], [1.0, hi, 1.0], &top, &side));
        return Look { parts, cross: None, opaque_cube: full && top_opaque(&top, &side) };
    }
    if id.ends_with("_stairs") {
        let (top, side) = make_faces(id).unwrap_or_else(|| (flat_face(id), flat_face(id)));
        let upside = prop(&props, "half") == Some("top");
        let (by0, by1, sy0, sy1) = if upside { (0.5, 1.0, 0.0, 0.5) } else { (0.0, 0.5, 0.5, 1.0) };
        parts.push(bx([0.0, by0, 0.0], [1.0, by1, 1.0], &top, &side));
        let facing = prop(&props, "facing").unwrap_or("north");
        let shape = prop(&props, "shape").unwrap_or("straight");
        // (x0,x1,z0,z1) of the raised half toward `facing`, then shape-adjusted
        let fwd = |f: &str| match f {
            "north" => (0.0, 1.0, 0.0, 0.5),
            "south" => (0.0, 1.0, 0.5, 1.0),
            "east" => (0.5, 1.0, 0.0, 1.0),
            _ => (0.0, 0.5, 0.0, 1.0),
        };
        let left_of = |f: &str| match f { "north" => "west", "south" => "east", "east" => "north", _ => "south" };
        let right_of = |f: &str| match f { "north" => "east", "south" => "west", "east" => "south", _ => "north" };
        let back = |f: &str| match f { "north" => "south", "south" => "north", "east" => "west", _ => "east" };
        let inter = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| (a.0.max(b.0), a.1.min(b.1), a.2.max(b.2), a.3.min(b.3));
        let mut rects: Vec<(f32, f32, f32, f32)> = Vec::new();
        match shape {
            "outer_left" => rects.push(inter(fwd(facing), fwd(left_of(facing)))),
            "outer_right" => rects.push(inter(fwd(facing), fwd(right_of(facing)))),
            "inner_left" => {
                rects.push(fwd(facing));
                rects.push(inter(fwd(left_of(facing)), fwd(back(facing))));
            }
            "inner_right" => {
                rects.push(fwd(facing));
                rects.push(inter(fwd(right_of(facing)), fwd(back(facing))));
            }
            _ => rects.push(fwd(facing)),
        }
        for r in rects {
            parts.push(bx([r.0, sy0, r.2], [r.1, sy1, r.3], &top, &side));
        }
        return Look { parts, cross: None, opaque_cube: false };
    }
    if id.ends_with("_carpet") || id.ends_with("_pressure_plate") {
        let name = if id.ends_with("_carpet") {
            match id {
                "moss_carpet" => "moss_block".to_string(),
                "pale_moss_carpet" => "pale_moss_block".to_string(),
                _ => id.replace("_carpet", "_wool"),
            }
        } else {
            id.to_string()
        };
        let (top, side) = make_faces(&name).unwrap_or_else(|| (flat_face(id), flat_face(id)));
        let (inset, h) = if id.ends_with("_carpet") { (0.0, 0.0625) } else { (0.0625, 0.0625) };
        parts.push(bx([inset, 0.0, inset], [1.0 - inset, h, 1.0 - inset], &top, &side));
        return Look { parts, cross: None, opaque_cube: false };
    }
    if id.ends_with("_fence") || id.ends_with("_wall") || id.ends_with("_pane") || id == "iron_bars" || id.ends_with("_bars") {
        let tex_id = if id.ends_with("_pane") { id.replace("_pane", "") } else { id.to_string() };
        let (top, side) = match id {
            "iron_bars" => pack.block("iron_bars").map(|t| (tex_face(t.clone(), [1.0; 3]), tex_face(t, [1.0; 3]))),
            _ if id.ends_with("_bars") => pack.block(id).map(|t| (tex_face(t.clone(), [1.0; 3]), tex_face(t, [1.0; 3]))),
            _ if id.ends_with("_pane") => pack.block(&tex_id).map(|t| (tex_face(t.clone(), [1.0; 3]), tex_face(t, [1.0; 3]))),
            _ => make_faces(id),
        }
        .unwrap_or_else(|| (flat_face(id), flat_face(id)));
        let thin = id.ends_with("_pane") || id.ends_with("bars");
        let wall = id.ends_with("_wall");
        let (p0, p1) = if thin { (0.4375, 0.5625) } else if wall { (0.25, 0.75) } else { (0.375, 0.625) };
        let post_h = if thin { 1.0 } else if wall { 1.0 } else { 1.0 };
        let mut any = false;
        let arm = |dir: &str, lo_y: f32, hi_y: f32| -> Part {
            let (a0, a1) = if thin { (0.4375, 0.5625) } else if wall { (0.3125, 0.6875) } else { (0.4375, 0.5625) };
            match dir {
                "north" => bx([a0, lo_y, 0.0], [a1, hi_y, p0], &top, &side),
                "south" => bx([a0, lo_y, p1], [a1, hi_y, 1.0], &top, &side),
                "east" => bx([p1, lo_y, a0], [1.0, hi_y, a1], &top, &side),
                _ => bx([0.0, lo_y, a0], [p0, hi_y, a1], &top, &side),
            }
        };
        for d in ["north", "south", "east", "west"] {
            let v = prop(&props, d);
            let on = matches!(v, Some("true") | Some("low") | Some("tall"));
            if !on {
                continue;
            }
            any = true;
            if thin {
                parts.push(arm(d, 0.0, 1.0));
            } else if wall {
                parts.push(arm(d, 0.0, if v == Some("tall") { 1.0 } else { 0.8125 }));
            } else {
                parts.push(arm(d, 0.375, 0.5625));
                parts.push(arm(d, 0.75, 0.9375));
            }
        }
        if !thin || !any {
            parts.push(bx([p0, 0.0, p0], [p1, post_h, p1], &top, &side));
        }
        return Look { parts, cross: None, opaque_cube: false };
    }
    if id.ends_with("_door") {
        let half = if prop(&props, "half") == Some("upper") { "top" } else { "bottom" };
        let t = pack.block(&format!("{id}_{half}"));
        let f = t.map(|t| tex_face(t, [1.0; 3])).unwrap_or_else(|| flat_face(id));
        let b = match prop(&props, "facing").unwrap_or("north") {
            "north" => ([0.0, 0.0, 0.8125], [1.0, 1.0, 1.0]),
            "south" => ([0.0, 0.0, 0.0], [1.0, 1.0, 0.1875]),
            "east" => ([0.0, 0.0, 0.0], [0.1875, 1.0, 1.0]),
            _ => ([0.8125, 0.0, 0.0], [1.0, 1.0, 1.0]),
        };
        return Look { parts: vec![bx(b.0, b.1, &f, &f)], cross: None, opaque_cube: false };
    }
    if id.ends_with("_trapdoor") {
        let f = pack.block(id).map(|t| tex_face(t, [1.0; 3])).unwrap_or_else(|| flat_face(id));
        let b = if prop(&props, "open") == Some("true") {
            match prop(&props, "facing").unwrap_or("north") {
                "north" => ([0.0, 0.0, 0.8125], [1.0, 1.0, 1.0]),
                "south" => ([0.0, 0.0, 0.0], [1.0, 1.0, 0.1875]),
                "east" => ([0.0, 0.0, 0.0], [0.1875, 1.0, 1.0]),
                _ => ([0.8125, 0.0, 0.0], [1.0, 1.0, 1.0]),
            }
        } else if prop(&props, "half") == Some("top") {
            ([0.0, 0.8125, 0.0], [1.0, 1.0, 1.0])
        } else {
            ([0.0, 0.0, 0.0], [1.0, 0.1875, 1.0])
        };
        return Look { parts: vec![bx(b.0, b.1, &f, &f)], cross: None, opaque_cube: false };
    }
    if id == "vine" || id == "glow_lichen" || id == "ladder" {
        let Some(t) = pack.block(id) else { return cube(flat_face(id), flat_face(id)) };
        let f = tex_face(t, tint_of(id));
        let mut any = false;
        for (d, b) in [
            ("north", ([0.0, 0.0, 0.0], [1.0, 1.0, 0.0625])),
            ("south", ([0.0, 0.0, 0.9375], [1.0, 1.0, 1.0])),
            ("east", ([0.9375, 0.0, 0.0], [1.0, 1.0, 1.0])),
            ("west", ([0.0, 0.0, 0.0], [0.0625, 1.0, 1.0])),
        ] {
            if prop(&props, d) == Some("true") || (id == "ladder" && prop(&props, "facing") == Some(d)) {
                parts.push(bx(b.0, b.1, &f, &f));
                any = true;
            }
        }
        if !any {
            parts.push(bx([0.0, 0.9375, 0.0], [1.0, 1.0, 1.0], &f, &f));
        }
        return Look { parts, cross: None, opaque_cube: false };
    }
    if matches!(id, "torch" | "wall_torch" | "soul_torch" | "redstone_torch" | "soul_wall_torch" | "redstone_wall_torch" | "lantern" | "soul_lantern" | "chain") {
        let name = id.replace("wall_", "");
        let t = pack.block(&name);
        let f = t.map(|t| tex_face(t, [1.0; 3])).unwrap_or_else(|| flat_face(id));
        let b = match name.as_str() {
            "lantern" | "soul_lantern" => {
                let y0 = if prop(&props, "hanging") == Some("true") { 0.0625 } else { 0.0 };
                ([0.3125, y0, 0.3125], [0.6875, y0 + 0.4375, 0.6875])
            }
            "chain" => ([0.40625, 0.0, 0.40625], [0.59375, 1.0, 0.59375]),
            _ => ([0.4375, 0.0, 0.4375], [0.5625, 0.625, 0.5625]),
        };
        return Look { parts: vec![bx(b.0, b.1, &f, &f)], cross: None, opaque_cube: false };
    }
    if id.ends_with("_log") || id.ends_with("_wood") || id.ends_with("_stem") || id.ends_with("_hyphae") {
        let (t, s) = cube_textures(pack, id).map(|(t, s)| (tex_face(t, [1.0; 3]), tex_face(s, [1.0; 3]))).unwrap_or_else(|| (flat_face(id), flat_face(id)));
        // Horizontal logs: swap the end-grain onto the axis faces by treating them as sideways cubes (approximation).
        return match prop(&props, "axis") {
            Some("x") | Some("z") => cube(s.clone(), if prop(&props, "axis") == Some("x") { t } else { s }),
            _ => cube(t, s),
        };
    }

    // ---- ordinary full cubes ----------------------------------------------------------------------------
    match make_faces(id) {
        Some((top, side)) => {
            let opaque = top_opaque(&top, &side);
            Look { parts: vec![bx([0.0; 3], [1.0; 3], &top, &side)], cross: None, opaque_cube: opaque }
        }
        None => {
            let f = flat_face(id);
            cube(f.clone(), f)
        }
    }
}

fn top_opaque(top: &Face, side: &Face) -> bool {
    let ok = |f: &Face| match &f.paint {
        Paint::Tex(t, _) => t.full_opaque() && f.alpha >= 1.0,
        Paint::Flat(_) => true,
    };
    ok(top) && ok(side)
}

// ---- sprite building ------------------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Px {
    rgba: [u8; 4],
    /// 0 none, 1 top, 2 +z, 3 +x; +4 when the hit lies on the cell boundary (receives AO)
    face: u8,
    a: u8,
    b: u8,
}

fn paint_sample(face: &Face, u: f32, v: f32, tpp: f32) -> [u8; 4] {
    match &face.paint {
        Paint::Flat(c) => {
            // light per-texel noise so flat fallbacks don't look like plastic
            let n = (crate::mix::unit_hash(7, (u * 16.0) as i32, 0, (v * 16.0) as i32) - 0.5) * 18.0;
            [(c[0] as f32 + n).clamp(0.0, 255.0) as u8, (c[1] as f32 + n).clamp(0.0, 255.0) as u8, (c[2] as f32 + n).clamp(0.0, 255.0) as u8, (255.0 * face.alpha) as u8]
        }
        Paint::Tex(t, tint) => {
            let p = t.sample(u, v, tpp);
            let mut c = [(p[0] as f32 * tint[0]) as u8, (p[1] as f32 * tint[1]) as u8, (p[2] as f32 * tint[2]) as u8, (p[3] as f32 * face.alpha) as u8];
            if let Some((o, ot)) = &face.overlay {
                let q = o.sample(u, v, tpp);
                if q[3] > 0 {
                    let a = q[3] as f32 / 255.0;
                    for i in 0..3 {
                        c[i] = (c[i] as f32 * (1.0 - a) + q[i] as f32 * ot[i] * a) as u8;
                    }
                    c[3] = 255;
                }
            }
            c
        }
    }
}

fn build_sprite(l: &Look, s: i32) -> Vec<Px> {
    let n = (2 * s) as usize;
    let sf = s as f32;
    let tpp = 16.0 / sf;
    let mut out = vec![Px::default(); n * n];
    for dy in 0..n {
        for dx in 0..n {
            let (fx, fy) = (dx as f32 + 0.5, dy as f32 + 0.5);
            let a = (fx - sf) / sf;
            let b = fy / sf;
            let c = a / 2.0 + 1.0 - b;
            if let Some((t, tint)) = &l.cross {
                // screen-aligned quad standing on the cell centre
                let (u, v) = ((fx - sf * 0.5) / sf, (fy - sf * 0.5) / sf);
                if (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) {
                    let p = t.sample(u, v, tpp);
                    if p[3] > 24 {
                        out[dy * n + dx] = Px { rgba: [(p[0] as f32 * tint[0]) as u8, (p[1] as f32 * tint[1]) as u8, (p[2] as f32 * tint[2]) as u8, 255], face: 2, a: 128, b: (255.0 * (1.0 - v)) as u8 };
                    }
                }
                continue;
            }
            // (t_exit, part index, axis) for each part hit
            let mut hits: Vec<(f32, usize, usize)> = Vec::new();
            for (i, p) in l.parts.iter().enumerate() {
                let lo = [p.lo[0] - a, p.lo[1] - c, p.lo[2]];
                let hi = [p.hi[0] - a, p.hi[1] - c, p.hi[2]];
                let tmin = lo[0].max(lo[1]).max(lo[2]);
                let (mut tmax, mut axis) = (hi[0], 0);
                for k in 1..3 {
                    if hi[k] < tmax {
                        tmax = hi[k];
                        axis = k;
                    }
                }
                if tmin < tmax - 1e-5 {
                    hits.push((tmax, i, axis));
                }
            }
            hits.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap());
            let mut acc: Option<Px> = None;
            for (t, i, axis) in hits {
                let p = &l.parts[i];
                let (x, y, z) = (t + a, t + c, t);
                let (face, fid, u, v, on_cell) = match axis {
                    1 => (&p.top, 1u8, x, z, p.hi[1] >= 0.999),
                    2 => (&p.side, 2u8, x, 1.0 - y, p.hi[2] >= 0.999),
                    _ => (&p.side, 3u8, 1.0 - z, 1.0 - y, p.hi[0] >= 0.999),
                };
                let col = paint_sample(face, u, v, tpp);
                if col[3] < 8 {
                    continue;
                }
                let (fa, fb) = match fid {
                    1 => (x, z),
                    2 => (x, y),
                    _ => (z, y),
                };
                let px = Px { rgba: col, face: fid + if on_cell { 4 } else { 0 }, a: (fa.clamp(0.0, 1.0) * 255.0) as u8, b: (fb.clamp(0.0, 1.0) * 255.0) as u8 };
                match acc {
                    None => acc = Some(px),
                    Some(ref mut front) => {
                        // composite the farther hit behind the translucent front sample
                        let fa_ = front.rgba[3] as f32 / 255.0;
                        for k in 0..3 {
                            front.rgba[k] = (front.rgba[k] as f32 * fa_ + col[k] as f32 * (1.0 - fa_)) as u8;
                        }
                        front.rgba[3] = (255.0f32.min(front.rgba[3] as f32 + col[3] as f32 * (1.0 - fa_))) as u8;
                    }
                }
                if acc.is_some_and(|p| p.rgba[3] >= 250) {
                    break;
                }
            }
            if let Some(p) = acc {
                out[dy * n + dx] = p;
            }
        }
    }
    out
}

// ---- scene -------------------------------------------------------------------------------------------------

pub fn available() -> bool {
    crate::textures::auto().is_some()
}

/// Picks a pixel scale so the image's longest side is about `target` px.
pub fn scale_for(g: &Grid, target: i32) -> i32 {
    let [sx, sy, sz] = g.size.map(|v| v as i32);
    let w = (sx + sz + 2) as f32;
    let h = (sx + sz) as f32 / 2.0 + sy as f32 + 2.0;
    ((target as f32 / w.max(h)) as i32).clamp(4, 28)
}

pub fn render(g: &Grid, s: i32) -> RgbImage {
    render_with(g, s, crate::textures::auto())
}

pub fn render_with(g: &Grid, s: i32, pack: Option<&Pack>) -> RgbImage {
    render_stats(g, s, pack).0
}

/// Renders and also returns the colour-balance histogram of the painted (non-sky) pixels.
pub fn render_stats(g: &Grid, s: i32, pack: Option<&Pack>) -> (RgbImage, Vec<f32>) {
    let [sx, sy, sz] = g.size.map(|v| v as i32);
    let (w, h) = ((sx + sz) * s + 2 * s, (sx + sz) * s / 2 + sy * s + 2 * s);
    let mut img = RgbImage::new(w as u32, h as u32);
    let mut painted = vec![false; (w * h) as usize];
    for y in 0..h {
        let t = y as f32 / h as f32;
        let c = Rgb([(120.0 + 95.0 * t) as u8, (170.0 + 60.0 * t) as u8, (235.0 + 15.0 * t) as u8]);
        for x in 0..w {
            img.put_pixel(x as u32, y as u32, c);
        }
    }
    let looks: Vec<Look> = g.palette.iter().map(|p| look(pack, p)).collect();
    let sprites: Vec<Vec<Px>> = looks.iter().map(|l| if l.parts.is_empty() && l.cross.is_none() { Vec::new() } else { build_sprite(l, s) }).collect();
    let opaque = |x: i32, y: i32, z: i32| -> bool {
        x >= 0 && y >= 0 && z >= 0 && x < sx && y < sy && z < sz && looks[g.data[(y * sx * sz + z * sx + x) as usize] as usize].opaque_cube
    };
    let ao = |side1: bool, side2: bool, corner: bool| -> f32 {
        let lvl = if side1 && side2 { 0 } else { 3 - (side1 as i32 + side2 as i32 + corner as i32) };
        0.55 + 0.45 * lvl as f32 / 3.0
    };
    const SHADE: [f32; 4] = [1.0, 1.0, 0.82, 0.64];
    // Sun from the front-left and above: soft cast shadows on top and +z faces (4 jittered probes per face).
    let light = [-0.5f32, 1.0, 0.6];
    let shadow = |origin: [f32; 3], jit: [[f32; 3]; 4]| -> f32 {
        let mut hit = 0;
        for j in jit {
            let o = [origin[0] + j[0], origin[1] + j[1], origin[2] + j[2]];
            let mut t = 0.25f32;
            while t < 14.0 {
                let p = [o[0] + light[0] * t, o[1] + light[1] * t, o[2] + light[2] * t];
                if opaque(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32) {
                    hit += 1;
                    break;
                }
                t += 0.35;
            }
        }
        1.0 - 0.34 * hit as f32 / 4.0
    };
    let (mut minx, mut miny, mut maxx, mut maxy) = (w, h, 0i32, 0i32);
    let (ox, oy) = (sz * s, sy * s);
    let n = (2 * s) as usize;
    for y in 0..sy {
        for x in 0..sx {
            for z in 0..sz {
                let id = g.data[(y * sx * sz + z * sx + x) as usize] as usize;
                if id == 0 || sprites[id].is_empty() {
                    continue;
                }
                if looks[id].opaque_cube && opaque(x + 1, y, z) && opaque(x, y + 1, z) && opaque(x, y, z + 1) {
                    continue;
                }
                // AO corner factors per face: [(0,0),(1,0),(0,1),(1,1)] over that face's (a, b) axes.
                let o = |dx: i32, dy: i32, dz: i32| opaque(x + dx, y + dy, z + dz);
                let sgn = |c: i32| if c == 0 { -1 } else { 1 };
                let mut ao_top = [1.0f32; 4];
                let mut ao_z = [1.0f32; 4];
                let mut ao_x = [1.0f32; 4];
                for i in 0..4 {
                    let (ca, cb) = ((i & 1) as i32, (i >> 1) as i32);
                    let (da, db) = (sgn(ca), sgn(cb));
                    ao_top[i] = ao(o(da, 1, 0), o(0, 1, db), o(da, 1, db)); // a = x, b = z
                    ao_z[i] = ao(o(da, 0, 1), o(0, db, 1), o(da, db, 1)); // a = x, b = y
                    ao_x[i] = ao(o(1, 0, da), o(1, db, 0), o(1, db, da)); // a = z, b = y
                }
                let (fxf, fyf, fzf) = (x as f32, y as f32, z as f32);
                let sh_top = shadow([fxf + 0.5, fyf + 1.02, fzf + 0.5], [[-0.3, 0.0, -0.3], [0.3, 0.0, -0.3], [-0.3, 0.0, 0.3], [0.3, 0.0, 0.3]]);
                let sh_z = shadow([fxf + 0.5, fyf + 0.5, fzf + 1.02], [[-0.3, -0.3, 0.0], [0.3, -0.3, 0.0], [-0.3, 0.3, 0.0], [0.3, 0.3, 0.0]]);
                let (px0, py0) = (ox + (x - z) * s, oy + (x + z) * s / 2 - y * s);
                for dy in 0..n {
                    let iy = py0 + dy as i32;
                    if iy < 0 || iy >= h {
                        continue;
                    }
                    for dx in 0..n {
                        let p = sprites[id][dy * n + dx];
                        if p.rgba[3] == 0 {
                            continue;
                        }
                        let ix = px0 + dx as i32;
                        if ix < 0 || ix >= w {
                            continue;
                        }
                        let fid = (p.face & 3) as usize;
                        let mut f = SHADE[fid] * match fid { 1 => sh_top, 2 => sh_z, _ => 1.0 };
                        if p.face & 4 != 0 {
                            let (a, b) = (p.a as f32 / 255.0, p.b as f32 / 255.0);
                            let q = match fid {
                                1 => &ao_top,
                                2 => &ao_z,
                                _ => &ao_x,
                            };
                            f *= q[0] * (1.0 - a) * (1.0 - b) + q[1] * a * (1.0 - b) + q[2] * (1.0 - a) * b + q[3] * a * b;
                        }
                        minx = minx.min(ix);
                        maxx = maxx.max(ix);
                        miny = miny.min(iy);
                        maxy = maxy.max(iy);
                        if p.rgba[3] > 200 {
                            painted[(iy * w + ix) as usize] = true;
                        }
                        let dst = img.get_pixel_mut(ix as u32, iy as u32);
                        let al = p.rgba[3] as f32 / 255.0;
                        for k in 0..3 {
                            dst[k] = (dst[k] as f32 * (1.0 - al) + (p.rgba[k] as f32 * f).min(255.0) * al) as u8;
                        }
                    }
                }
            }
        }
    }
    let stats = crate::colorstat::histogram(&img, |x, y, _| painted[(y as i32 * w + x as i32) as usize]);
    if maxx < minx {
        return (img, stats);
    }
    let m = (s * 2).max(12);
    let (x0, y0) = ((minx - m).max(0), (miny - m).max(0));
    let (x1, y1) = ((maxx + m).min(w - 1), (maxy + m).min(h - 1));
    (image::imageops::crop_imm(&img, x0 as u32, y0 as u32, (x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32).to_image(), stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(blocks: &[(&str, [usize; 3])], size: [usize; 3]) -> Grid {
        let mut palette = vec!["minecraft:air".to_string()];
        let mut data = vec![0u32; size[0] * size[1] * size[2]];
        for (b, [x, y, z]) in blocks {
            let id = match palette.iter().position(|p| p == b) {
                Some(i) => i,
                None => {
                    palette.push(b.to_string());
                    palette.len() - 1
                }
            };
            data[y * size[0] * size[2] + z * size[0] + x] = id as u32;
        }
        Grid { origin: [0; 3], size, palette, data }
    }

    #[test]
    fn renders_without_textures_and_with_shapes() {
        let g = grid(
            &[("minecraft:stone", [0, 0, 0]), ("minecraft:oak_stairs[facing=east,half=bottom,shape=straight]", [1, 0, 0]), ("minecraft:stone_slab[type=top]", [0, 1, 0]), ("minecraft:oak_fence[north=true]", [1, 1, 0])],
            [3, 3, 3],
        );
        let img = render_with(&g, 8, None);
        assert!(img.width() > 40 && img.width() <= (3 + 3) * 8 + 16);
        // something other than sky was painted
        let sky = *img.get_pixel(0, 0);
        assert!(img.pixels().any(|p| (p[0] as i32 - sky[0] as i32).abs() > 40));
    }

    #[test]
    fn textured_render_if_game_is_installed() {
        let Some(pack) = crate::textures::auto() else { return };
        let g = grid(&[("minecraft:grass_block", [0, 0, 0]), ("minecraft:short_grass", [0, 1, 0]), ("minecraft:deepslate_brick_stairs[facing=north]", [1, 0, 0])], [2, 2, 1]);
        let img = render_with(&g, 16, Some(pack));
        assert!(img.width() > 0);
        // grass top is green-dominant somewhere
        assert!(img.pixels().any(|p| p[1] as i32 > p[0] as i32 + 20 && p[1] as i32 > p[2] as i32 + 20));
    }
}
