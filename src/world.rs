//! Compiles a [`Plan`] into a dense voxel [`Grid`].

use rustc_hash::FxHashMap;

use crate::block::{self, base_id, canonical, is_air, with_props};
use crate::mix::Spec;
use crate::plan::{Op, Plan};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_blocks: usize,
    /// Coordinates are clamped to `[-bound, bound]` on every axis.
    pub bound: i32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_blocks: 500_000, bound: 256 }
    }
}

/// Dense, palette-indexed block volume. Index order is `y * sx * sz + z * sx + x`.
#[derive(Debug, Clone)]
pub struct Grid {
    pub origin: [i32; 3],
    pub size: [usize; 3],
    /// `palette[0]` is always `minecraft:air`.
    pub palette: Vec<String>,
    pub data: Vec<u32>,
}

/// Rotates a grid a quarter turn about the vertical axis (x,z) -> (sz-1-z, x). Block-state facings are not rotated.
pub fn rotate_y(g: &Grid) -> Grid {
    let [sx, sy, sz] = g.size;
    let mut data = vec![0u32; g.data.len()];
    for y in 0..sy {
        for z in 0..sz {
            for x in 0..sx {
                let (nx, nz) = (sz - 1 - z, x);
                data[y * sz * sx + nz * sz + nx] = g.data[y * sx * sz + z * sx + x];
            }
        }
    }
    Grid { origin: g.origin, size: [sz, sy, sx], palette: g.palette.clone(), data }
}

impl Grid {
    pub fn volume(&self) -> usize {
        self.size[0] * self.size[1] * self.size[2]
    }

    pub fn block_count(&self) -> usize {
        self.data.iter().filter(|&&i| i != 0).count()
    }

    pub fn at(&self, x: usize, y: usize, z: usize) -> u32 {
        self.data[y * self.size[0] * self.size[2] + z * self.size[0] + x]
    }

    /// Material list by base block id, most used first.
    pub fn materials(&self) -> Vec<(String, usize)> {
        let mut per_state = vec![0usize; self.palette.len()];
        for &i in &self.data {
            per_state[i as usize] += 1;
        }
        let mut by_base: FxHashMap<&str, usize> = FxHashMap::default();
        for (i, n) in per_state.iter().enumerate().skip(1) {
            *by_base.entry(base_id(&self.palette[i])).or_default() += n;
        }
        let mut v: Vec<(String, usize)> = by_base.into_iter().map(|(k, n)| (k.to_string(), n)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v
    }
}

pub struct World {
    cells: FxHashMap<(i32, i32, i32), u32>,
    names: Vec<String>,
    air: Vec<bool>,
    lookup: FxHashMap<String, u32>,
    limits: Limits,
    pub truncated: bool,
    /// positions touched while capturing an op for symmetry
    log: Option<Vec<(i32, i32, i32)>>,
    /// secondary material for the current op (`block2`), used by patterns
    alt: Option<Spec>,
}

/// Outer-corner stair for a cell whose rise is `fx` along x and `fz` along z: facing `fx`, left/right shape chosen so the
/// raised quarter sits on the `fz` side.
fn stair_corner<'a>(fx: &'a str, fz: &str) -> (&'a str, &'static str) {
    let right_of = match fx { "north" => "east", "south" => "west", "east" => "south", _ => "north" };
    (fx, if right_of == fz { "outer_right" } else { "outer_left" })
}

fn ragged_cut(op: &Op, x: i32, z: i32) -> i32 {
    (op.ragged * crate::mix::unit_hash(op.seed, x, 3, z).powf(1.4)).round() as i32
}

fn minmax(a: i32, b: i32) -> (i32, i32) {
    (a.min(b), a.max(b))
}

impl World {
    pub fn new(limits: Limits) -> Self {
        World {
            cells: FxHashMap::default(),
            names: Vec::new(),
            air: Vec::new(),
            lookup: FxHashMap::default(),
            limits,
            truncated: false,
            log: None,
            alt: None,
        }
    }

    pub fn compile(plan: &Plan, limits: Limits) -> World {
        let mut w = World::new(limits);
        for op in &plan.ops {
            w.apply(plan, op);
        }
        w
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    fn intern(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.lookup.get(s) {
            return id;
        }
        let canon = canonical(s);
        let id = match self.lookup.get(&canon) {
            Some(&id) => id,
            None => {
                let id = self.names.len() as u32;
                self.air.push(is_air(&canon));
                self.names.push(canon.clone());
                self.lookup.insert(canon, id);
                id
            }
        };
        self.lookup.insert(s.to_string(), id);
        id
    }

    fn inb(&self, x: i32, y: i32, z: i32) -> bool {
        let b = self.limits.bound;
        x.abs() <= b && y.abs() <= b && z.abs() <= b
    }

    pub fn put(&mut self, x: i32, y: i32, z: i32, state: &str) {
        if !self.inb(x, y, z) {
            return;
        }
        let id = self.intern(state);
        let pos = (x, y, z);
        if let Some(l) = &mut self.log {
            l.push(pos);
        }
        if self.air[id as usize] {
            self.cells.remove(&pos);
            return;
        }
        if !self.cells.contains_key(&pos) && self.cells.len() >= self.limits.max_blocks {
            self.truncated = true;
            return;
        }
        self.cells.insert(pos, id);
    }

    fn rm(&mut self, x: i32, y: i32, z: i32) {
        if let Some(l) = &mut self.log {
            l.push((x, y, z));
        }
        self.cells.remove(&(x, y, z));
    }

    /// Like `put_spec`, but picks `block2` where the op's `pattern` matches (world coordinates, so tiles line up across ops).
    fn put_pat(&mut self, op: &Op, x: i32, y: i32, z: i32, spec: &Spec) {
        if let (Some(pat), Some(alt)) = (op.pattern.as_deref(), self.alt.clone()) {
            let p = op.period.max(2);
            let hit = match pat.to_ascii_lowercase().as_str() {
                "checker" => (x + z).rem_euclid(2) == 0,
                "stripes_x" | "stripes" => x.rem_euclid(p) == 0,
                "stripes_z" => z.rem_euclid(p) == 0,
                "grid" => x.rem_euclid(p) == 0 || z.rem_euclid(p) == 0,
                "dots" => x.rem_euclid(p) == 0 && z.rem_euclid(p) == 0,
                "diag" => (x + z).rem_euclid(p) == 0,
                "layers" => y.rem_euclid(p) == 0,
                _ => false,
            };
            if hit {
                return self.put_spec(x, y, z, &alt);
            }
        }
        self.put_spec(x, y, z, spec);
    }

    fn put_spec(&mut self, x: i32, y: i32, z: i32, spec: &Spec) {
        if self.inb(x, y, z) {
            self.put(x, y, z, spec.pick(x, y, z));
        }
    }

    fn range(&self, lo: i32, hi: i32) -> std::ops::RangeInclusive<i32> {
        let b = self.limits.bound;
        lo.max(-b)..=hi.min(b)
    }

    fn apply(&mut self, plan: &Plan, op: &Op) {
        let sym = op.sym.as_deref().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty() && s != "none");
        match sym {
            Some(sym) => {
                let outer = self.log.replace(Vec::new());
                self.apply_inner(plan, op);
                let touched = self.log.take().unwrap_or_default();
                self.log = outer;
                self.replicate(touched, &sym);
            }
            None => self.apply_inner(plan, op),
        }
    }

    fn apply_inner(&mut self, plan: &Plan, op: &Op) {
        if op.kind.eq_ignore_ascii_case("repeat") {
            return self.repeat(plan, op);
        }
        self.alt = op.block2.as_deref().and_then(|b| plan.resolve(b));
        self.apply_one(plan, op);
    }

    /// Copies everything an op changed onto its symmetric images (mirror x→-x / z→-z, quarter turns about the origin).
    fn replicate(&mut self, mut touched: Vec<(i32, i32, i32)>, sym: &str) {
        touched.sort_unstable();
        touched.dedup();
        // (quarter turns, mirror x, mirror z)
        let ts: Vec<(u8, bool, bool)> = match sym {
            "x" => vec![(0, true, false)],
            "z" => vec![(0, false, true)],
            "xz" | "zx" | "mirror" => vec![(0, true, false), (0, false, true), (0, true, true)],
            "rot2" => vec![(2, false, false)],
            "rot4" | "rot" => vec![(1, false, false), (2, false, false), (3, false, false)],
            "d4" | "all" => vec![(1, false, false), (2, false, false), (3, false, false), (0, true, false), (1, true, false), (2, true, false), (3, true, false)],
            _ => return,
        };
        let snap: Vec<((i32, i32, i32), Option<String>)> =
            touched.iter().map(|p| (*p, self.cells.get(p).map(|&id| self.names[id as usize].clone()))).collect();
        for (q, mx, mz) in ts {
            for ((x, y, z), st) in &snap {
                let (mut nx, mut nz) = (if mx { -*x } else { *x }, if mz { -*z } else { *z });
                for _ in 0..q {
                    (nx, nz) = (-nz, nx);
                }
                match st {
                    Some(state) => self.put(nx, *y, nz, &crate::block::transform_state(state, q, mx, mz)),
                    None => self.rm(nx, *y, nz),
                }
            }
        }
    }

    /// Stamps the result of `ops` (compiled in isolation) at several offsets.
    fn repeat(&mut self, plan: &Plan, op: &Op) {
        let mut offs: Vec<[i32; 3]> = op
            .at
            .iter()
            .filter(|a| a.len() >= 2)
            .map(|a| if a.len() >= 3 { [a[0], a[1], a[2]] } else { [a[0], 0, a[1]] })
            .collect();
        let n = op.count.clamp(0, 512);
        if n > 0 && op.radius > 0 {
            for i in 0..n {
                let th = (op.angle as f64).to_radians() + std::f64::consts::TAU * i as f64 / n as f64;
                offs.push([op.x + (op.radius as f64 * th.cos()).round() as i32, op.y, op.z + (op.radius as f64 * th.sin()).round() as i32]);
            }
        } else if n > 0 {
            for i in 0..n {
                offs.push([op.dx * i, op.dy * i, op.dz * i]);
            }
        }
        offs.truncate(512);
        let mut scratch = World::new(self.limits);
        for sub in &op.ops {
            scratch.apply(plan, sub);
        }
        let stamp: Vec<((i32, i32, i32), String)> = scratch.cells.iter().map(|(p, &id)| (*p, scratch.names[id as usize].clone())).collect();
        for o in offs {
            for ((x, y, z), st) in &stamp {
                self.put(x + o[0], y + o[1], z + o[2], st);
            }
        }
        self.truncated |= scratch.truncated;
    }

    fn apply_one(&mut self, plan: &Plan, op: &Op) {
        match op.kind.to_ascii_lowercase().as_str() {
            "gable_roof" => return self.gable_roof(plan, op),
            "lean_to_roof" => return self.lean_to_roof(plan, op),
            "tile" => return self.tile(plan, op),
            _ => {}
        }
        let Some(spec) = op.block.as_deref().and_then(|b| plan.resolve(b)).or_else(|| {
            // `erode` removes blocks and needs no material.
            (op.kind.eq_ignore_ascii_case("scatter") && op.mode.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("erode")))
                .then(|| Spec::One("minecraft:air".into()))
        }) else {
            return;
        };
        match op.kind.to_ascii_lowercase().as_str() {
            "set" => self.put_spec(op.x, op.y, op.z, &spec),
            "box" => self.fill_box(op, false, &spec),
            "hollow_box" => self.fill_box(op, true, &spec),
            "walls" => self.walls(op, &spec),
            "pillars" => self.pillars(op, &spec),
            "line" => self.line(op, &spec),
            "cylinder" => self.cylinder(op, &spec),
            "sphere" => self.sphere(op, &spec),
            "arch" => self.arch(op, &spec),
            "spire" | "pyramid" => self.spire(plan, op, &spec),
            "scatter" => self.scatter(op, &spec),
            "terrain" => self.terrain(plan, op, &spec),
            "rim" => self.rim(op, &spec),
            "stairs" => self.stairs(plan, op, &spec),
            _ => {}
        }
    }

    fn fill_box(&mut self, op: &Op, hollow: bool, spec: &Spec) {
        let (x0, x1) = minmax(op.x1, op.x2);
        let (y0, y1) = minmax(op.y1, op.y2);
        let (z0, z1) = minmax(op.z1, op.z2);
        let t = op.thickness.max(1);
        let floors = hollow && op.period > 1;
        for y in self.range(y0, y1) {
            for x in self.range(x0, x1) {
                for z in self.range(z0, z1) {
                    if op.ragged > 0.0 && y > y1 - ragged_cut(op, x, z) {
                        continue;
                    }
                    if hollow && x >= x0 + t && x <= x1 - t && y >= y0 + t && y <= y1 - t && z >= z0 + t && z <= z1 - t {
                        // interior decks every `period` layers (material `block2`, else `block`)
                        if floors && (y - y0) % op.period == 0 {
                            let alt = self.alt.clone();
                            self.put_spec(x, y, z, alt.as_ref().unwrap_or(spec));
                        }
                        continue;
                    }
                    if floors && hollow && op.pattern.is_none() {
                        self.put_spec(x, y, z, spec);
                        continue;
                    }
                    self.put_pat(op, x, y, z, spec);
                }
            }
        }
    }

    fn walls(&mut self, op: &Op, spec: &Spec) {
        let (x0, x1) = minmax(op.x1, op.x2);
        let (y0, y1) = minmax(op.y1, op.y2);
        let (z0, z1) = minmax(op.z1, op.z2);
        for y in self.range(y0, y1) {
            for x in self.range(x0, x1) {
                for z in self.range(z0, z1) {
                    if op.ragged > 0.0 && y > y1 - ragged_cut(op, x, z) {
                        continue;
                    }
                    let t = op.thickness.max(1);
                    if x < x0 + t || x > x1 - t || z < z0 + t || z > z1 - t {
                        self.put_pat(op, x, y, z, spec);
                    }
                }
            }
        }
    }

    fn pillars(&mut self, op: &Op, spec: &Spec) {
        let (y0, y1) = minmax(op.y1, op.y2);
        for (cx, cz) in [(op.x1, op.z1), (op.x2, op.z1), (op.x1, op.z2), (op.x2, op.z2)] {
            for y in self.range(y0, y1) {
                self.put_spec(cx, y, cz, spec);
            }
        }
    }

    fn line(&mut self, op: &Op, spec: &Spec) {
        let steps = (op.x2 - op.x1).abs().max((op.y2 - op.y1).abs()).max((op.z2 - op.z1).abs());
        if steps == 0 {
            return self.put_spec(op.x1, op.y1, op.z1, spec);
        }
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            let lerp = |a: i32, b: i32| (a as f64 + (b - a) as f64 * t).round() as i32;
            self.put_spec(lerp(op.x1, op.x2), lerp(op.y1, op.y2), lerp(op.z1, op.z2), spec);
        }
    }

    fn cylinder(&mut self, op: &Op, spec: &Spec) {
        let b = self.limits.bound;
        let r = op.radius.clamp(1, b);
        let h = op.height.clamp(1, b * 2);
        let outer = (r as f64 + 0.35).powi(2);
        let inner = if op.radius2 > 0 { ((op.radius2.min(r) as f64 - 0.65).max(0.0)).powi(2) } else if op.hollow { ((r as f64 - 0.65).max(0.0)).powi(2) } else { -1.0 };
        for dy in 0..h {
            for dx in -r..=r {
                for dz in -r..=r {
                    let d = (dx * dx + dz * dz) as f64;
                    if d <= outer && d >= inner {
                        self.put_spec(op.x + dx, op.y + dy, op.z + dz, spec);
                    }
                }
            }
        }
    }

    fn sphere(&mut self, op: &Op, spec: &Spec) {
        let r = op.radius.clamp(1, self.limits.bound);
        let outer = (r as f64 + 0.35).powi(2);
        let inner = if op.hollow { ((r as f64 - 0.95).max(0.0)).powi(2) } else { -1.0 };
        for dy in -r..=r {
            for dx in -r..=r {
                for dz in -r..=r {
                    let d = (dx * dx + dy * dy + dz * dz) as f64;
                    if d <= outer && d >= inner {
                        self.put_spec(op.x + dx, op.y + dy, op.z + dz, spec);
                    }
                }
            }
        }
    }

    /// Elliptical arch between two feet on the same y. Span along the longer of x/z; `height` = rise
    /// (default half the span → semicircle), `thickness` = ring thickness, `width` = blocks perpendicular.
    fn arch(&mut self, op: &Op, spec: &Spec) {
        let along_x = (op.x2 - op.x1).abs() >= (op.z2 - op.z1).abs();
        let (a, b) = if along_x { minmax(op.x1, op.x2) } else { minmax(op.z1, op.z2) };
        let perp0 = if along_x { op.z1 } else { op.x1 };
        let width = op.width.max(1);
        let half = (b - a) as f64 / 2.0 + 0.5;
        let centre = (a + b) as f64 / 2.0;
        let rise = if op.height > 0 { op.height as f64 } else { half };
        let th = op.thickness.max(1) as f64;
        let (ih, ir) = ((half - th).max(0.0), (rise - th).max(0.0));
        let p = match op.style.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("pointed") | Some("gothic") => 1.45,
            Some("stepped") | Some("square") | Some("boxy") => 3.6,
            _ => 2.0,
        };
        for u in a..=b {
            let du = u as f64 - centre;
            for v in 0..=(rise.ceil() as i32 + 1) {
                let outer = (du / half).abs().powf(p) + (v as f64 / rise).powf(p) <= 1.0;
                let inner = ih > 0.0 && ir > 0.0 && (du / ih).abs().powf(p) + (v as f64 / ir).powf(p) < 1.0;
                if outer && !inner {
                    for w in 0..width {
                        let (x, z) = if along_x { (u, perp0 + w) } else { (perp0 + w, u) };
                        self.put_spec(x, op.y1 + v, z, spec);
                    }
                }
            }
        }
    }

    /// Tapered tower: cross-section shrinks from `radius` (base) to `radius2` (top) along `curve`, square or `round`.
    /// `jag` roughens the silhouette (vertical rock strata + per-column edge noise); `leanX/leanZ` shift the top sideways.
    fn spire(&mut self, plan: &Plan, op: &Op, spec: &Spec) {
        let (r0, r1) = (op.radius.max(1) as f64, op.radius2.max(0) as f64);
        let h = op.height.clamp(1, self.limits.bound * 2);
        let curve = if op.curve > 0.0 { op.curve as f64 } else { 1.0 };
        let jag = op.jag.max(0.0) as f64;
        let inside = |dx: f64, dz: f64, r: f64| {
            if op.round {
                dx * dx + dz * dz <= (r + 0.35).powi(2)
            } else {
                dx.abs() <= r && dz.abs() <= r
            }
        };
        let tier = op.tier.max(1);
        let thick = if op.thickness > 0 { op.thickness as f64 } else if op.stair_block.is_some() { 2.0 } else { 1.0 };
        let stairs = if op.round { None } else { op.stair_block.as_deref().and_then(|b| plan.resolve(b)) };
        let tiers = ((h + tier - 1) / tier).max(1);
        // A hollow shell must be thick enough that consecutive layers share faces (not just corners) as the radius shrinks.
        let thick = if op.hollow && tiers > 1 { thick.max(((r1 - r0).abs() / (tiers - 1) as f64).ceil() + 1.0) } else { thick };
        let radius_at = |dy: i32| -> f64 {
            let k = (dy / tier).min(tiers - 1);
            let t = if tiers > 1 { k as f64 / (tiers - 1) as f64 } else { 0.0 };
            r0 + (r1 - r0) * t.powf(curve)
        };
        for dy in 0..h {
            let r = radius_at(dy);
            let t = if h > 1 { dy as f64 / (h - 1) as f64 } else { 0.0 };
            let (ox, oz) = ((op.lean_x as f64 * t).round() as i32, (op.lean_z as f64 * t).round() as i32);
            // Whole-layer wobble keeps the profile uneven; per-column noise (stable over 3-block strata) makes ridges.
            let wobble = (crate::mix::unit_hash(op.seed, 0, dy, 91) as f64 - 0.5) * jag;
            let reach = (r + jag * 2.0).ceil() as i32 + 1;
            let (r_up, r_down) = (radius_at((dy + 1).min(h - 1)), radius_at((dy - 1).max(0)));
            for dx in -reach..=reach {
                for dz in -reach..=reach {
                    let n = if jag > 0.0 { (crate::mix::unit_hash(op.seed, dx, dy / 3, dz) as f64 - 0.5) * 2.0 * jag } else { 0.0 };
                    let reff = (r + wobble + n).max(if r > 0.5 { 0.6 } else { 0.0 });
                    let (fx, fz) = (dx as f64, dz as f64);
                    if !inside(fx, fz, reff) || (op.hollow && inside(fx, fz, reff - thick) && dy > 0 && dy < h - 1) {
                        continue;
                    }
                    if let Some(st) = &stairs {
                        // Outer ring cells whose top (or underside, for inverted pyramids) is exposed become inward-facing stairs.
                        let ring = !inside(fx, fz, r - 1.0);
                        let top_open = dy == h - 1 || !inside(fx, fz, r_up);
                        let bottom_open = dy == 0 || !inside(fx, fz, r_down);
                        if ring && (top_open != bottom_open || (top_open && bottom_open && r1 >= r0)) && dy > 0 && dy < h - 1 {
                            let half = if top_open && !(bottom_open && r1 < r0) { "bottom" } else { "top" };
                            let fxd = if dx > 0 { "west" } else { "east" };
                            let fzd = if dz > 0 { "north" } else { "south" };
                            let (facing, shape) = if dx.abs() == dz.abs() && dx != 0 {
                                stair_corner(fxd, fzd)
                            } else if dx.abs() > dz.abs() {
                                (fxd, "straight")
                            } else {
                                (fzd, "straight")
                            };
                            let state = st.pick(op.x + dx + ox, op.y + dy, op.z + dz + oz).to_string();
                            self.put(op.x + dx + ox, op.y + dy, op.z + dz + oz, &crate::block::with_props(&state, &format!("facing={facing},half={half},shape={shape}")));
                            continue;
                        }
                    }
                    let (px, py, pz) = (op.x + dx + ox, op.y + dy, op.z + dz + oz);
                    if op.pattern.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("tiers")) {
                        let alt = self.alt.clone();
                        match alt {
                            Some(a) if (dy / tier) % op.period.max(2) == 0 => self.put_spec(px, py, pz, &a),
                            _ => self.put_spec(px, py, pz, spec),
                        }
                    } else {
                        self.put_pat(op, px, py, pz, spec);
                    }
                }
            }
            // interior decks of hollow pyramids: every `period` layers, material `block2` (else `block`)
            if op.hollow && op.period > 1 && dy > 0 && dy < h - 1 && dy % op.period == 0 {
                let alt = self.alt.clone();
                let inner = (r - thick).floor() as i32;
                for dx in -inner..=inner {
                    for dz in -inner..=inner {
                        if inside(dx as f64, dz as f64, r - thick) {
                            self.put_spec(op.x + dx + ox, op.y + dy, op.z + dz + oz, alt.as_ref().unwrap_or(spec));
                        }
                    }
                }
            }
        }
    }

    /// Ground relief for dioramas and bases over the box x1..x2 / z1..z2. Columns are filled from `y1` up to a
    /// surface of `y + height * f(x,z)`; `style`: `noise` (rolling, default), `hill` (dome), `plateau`, `ridge`,
    /// `crater` (bowl carved down from `y`). `block` = body, `topBlock` = surface layer, `scale` = feature size.
    fn terrain(&mut self, plan: &Plan, op: &Op, spec: &Spec) {
        let (x0, x1) = minmax(op.x1, op.x2);
        let (z0, z1) = minmax(op.z1, op.z2);
        let top = op.top_block.as_deref().and_then(|b| plan.resolve(b));
        let style = op.style.as_deref().unwrap_or("noise").to_ascii_lowercase();
        let scale = if op.scale > 0 { op.scale as f64 } else { 8.0 };
        let amp = op.height as f64;
        let floor = if op.y1 < op.y { op.y1 } else { op.y - 2 };
        let (cx, cz) = ((x0 + x1) as f64 / 2.0, (z0 + z1) as f64 / 2.0);
        let (hx, hz) = (((x1 - x0) as f64 / 2.0).max(1.0), ((z1 - z0) as f64 / 2.0).max(1.0));
        let noise = |x: i32, z: i32, sc: f64| -> f64 {
            let (fx, fz) = (x as f64 / sc, z as f64 / sc);
            let (ix, iz) = (fx.floor(), fz.floor());
            let (tx, tz) = (fx - ix, fz - iz);
            let sm = |t: f64| t * t * (3.0 - 2.0 * t);
            let v = |a: f64, b: f64| crate::mix::unit_hash(op.seed, a as i32, 7, b as i32) as f64;
            let top_l = v(ix, iz) * (1.0 - sm(tx)) + v(ix + 1.0, iz) * sm(tx);
            let bot_l = v(ix, iz + 1.0) * (1.0 - sm(tx)) + v(ix + 1.0, iz + 1.0) * sm(tx);
            top_l * (1.0 - sm(tz)) + bot_l * sm(tz)
        };
        for x in self.range(x0, x1) {
            for z in self.range(z0, z1) {
                let n = noise(x, z, scale) * 0.75 + noise(x, z, scale / 2.5) * 0.25;
                let d = (((x as f64 - cx) / hx).powi(2) + ((z as f64 - cz) / hz).powi(2)).sqrt();
                let dome = (1.0 - d).clamp(0.0, 1.0);
                let dome = dome * dome * (3.0 - 2.0 * dome);
                let f = match style.as_str() {
                    "hill" => dome * (0.85 + 0.3 * n),
                    "plateau" => (dome * 2.4).min(1.0) * (0.9 + 0.1 * n),
                    "crater" => -(dome * (0.9 + 0.2 * n)),
                    "ridge" => {
                        let along = ((x as f64 - cx) / hx).abs().max(((z as f64 - cz) / hz).abs() * 0.0);
                        ((1.0 - ((z as f64 - cz) / hz).abs()).clamp(0.0, 1.0) * (1.0 - along * 0.6) * (0.7 + 0.5 * n)).max(0.0)
                    }
                    _ => n,
                };
                let surf = op.y + (amp * f).round() as i32;
                if surf < op.y {
                    for y in surf + 1..=op.y {
                        self.rm(x, y, z);
                    }
                }
                for y in self.range(floor, surf) {
                    let layer = if y == surf { top.as_ref().unwrap_or(spec) } else { spec };
                    self.put_spec(x, y, z, layer);
                }
            }
        }
    }

    /// Repeats a 2D motif over a region: floors (axis y), or walls (axis z / x). The in-plane origin is the region's
    /// min corner (walls: top-left as seen with u = x or z increasing, v downward). Cells use `block` for `#`,
    /// `block2` for `.`, `block3` for `+`; custom `rows` + `legend` override the built-in `motif`.
    fn tile(&mut self, plan: &Plan, op: &Op) {
        let grid: Vec<Vec<u8>> = if !op.rows.is_empty() {
            op.rows.iter().map(|r| r.bytes().collect()).collect()
        } else if let Some(g) = op.motif.as_deref().and_then(|m| crate::motif::make(m, op.period.max(0) as usize)) {
            g
        } else {
            return;
        };
        let (mh, mw) = (grid.len() as i32, grid.iter().map(|r| r.len()).max().unwrap_or(0) as i32);
        if mh == 0 || mw == 0 {
            return;
        }
        // materials per motif char
        let res = |k: &Option<String>| k.as_deref().and_then(|b| plan.resolve(b));
        let (m_main, m_field, m_acc) = (res(&op.block), res(&op.block2), res(&op.block3));
        let mut legend: std::collections::HashMap<u8, Spec> = std::collections::HashMap::new();
        for (k, v) in &op.legend {
            if let (Some(c), Some(sp)) = (k.bytes().next(), plan.resolve(v)) {
                legend.insert(c, sp);
            }
        }
        let custom = !op.rows.is_empty();
        let pick = |c: u8| -> Option<&Spec> {
            if let Some(l) = legend.get(&c) {
                return Some(l);
            }
            if custom && !legend.is_empty() {
                return None;
            }
            match c {
                b'#' => m_main.as_ref(),
                b'.' => m_field.as_ref(),
                b'+' => m_acc.as_ref().or(m_main.as_ref()),
                _ => None,
            }
        };
        let (x0, x1) = minmax(op.x1, op.x2);
        let (y0, y1) = minmax(op.y1, op.y2);
        let (z0, z1) = minmax(op.z1, op.z2);
        let axis = match op.axis.as_deref().map(|a| a.to_ascii_lowercase()) {
            Some(a) if a == "x" || a == "y" || a == "z" => a,
            _ => {
                let ext = [("x", x1 - x0), ("y", y1 - y0), ("z", z1 - z0)];
                ext.iter().min_by_key(|e| e.1).map(|e| e.0).unwrap_or("y").to_string()
            }
        };
        let sc = op.scale.max(1);
        let gap = op.gap.max(0);
        let (tw, th) = (mw * sc + gap, mh * sc + gap);
        // in-plane extent for centring
        let (ext_u, _ext_v) = match axis.as_str() {
            "y" => (x1 - x0 + 1, z1 - z0 + 1),
            "z" => (x1 - x0 + 1, y1 - y0 + 1),
            _ => (z1 - z0 + 1, y1 - y0 + 1),
        };
        let ext_v = match axis.as_str() {
            "y" => z1 - z0 + 1,
            _ => y1 - y0 + 1,
        };
        let (cu, cv) = if op.center { (((ext_u - mw * sc) % tw.max(1)) / 2, ((ext_v - mh * sc) % th.max(1)) / 2) } else { (0, 0) };
        let flip = op.flip.as_deref().unwrap_or("").to_ascii_lowercase();
        for y in self.range(y0, y1) {
            for x in self.range(x0, x1) {
                for z in self.range(z0, z1) {
                    let (u, v) = match axis.as_str() {
                        "y" => (x - x0, z - z0),
                        "z" => (x - x0, y1 - y),
                        _ => (z - z0, y1 - y),
                    };
                    let (u, v) = (u - cu + op.dx, v - cv + op.dy);
                    let (tx, ty) = (u.div_euclid(tw), v.div_euclid(th));
                    let (mut iu, mut iv) = (u.rem_euclid(tw), v.rem_euclid(th));
                    if iu >= mw * sc || iv >= mh * sc {
                        continue; // inside the gap between tiles
                    }
                    if flip.contains('u') && tx.rem_euclid(2) == 1 {
                        iu = mw * sc - 1 - iu;
                    }
                    if flip.contains('v') && ty.rem_euclid(2) == 1 {
                        iv = mh * sc - 1 - iv;
                    }
                    let c = grid[(iv / sc) as usize].get((iu / sc) as usize).copied().unwrap_or(b' ');
                    if let Some(sp) = pick(c) {
                        let sp = sp.clone();
                        self.put_spec(x, y, z, &sp);
                    }
                }
            }
        }
    }

    /// Ring of stairs/slabs/blocks around a rectangle (cornices, ledges, coping, parapet lips). Stairs rise `in`ward or
    /// `out`ward (default out) with correct outer-corner shapes; `half` top|bottom; `thickness` = number of concentric rings;
    /// `height` = stacked layers.
    fn rim(&mut self, op: &Op, spec: &Spec) {
        let (x0, x1) = minmax(op.x1, op.x2);
        let (z0, z1) = minmax(op.z1, op.z2);
        let y = if op.y != 0 { op.y } else { op.y1 };
        let inward = op.facing.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("in") || f.eq_ignore_ascii_case("inward"));
        let half = if op.half.as_deref().is_some_and(|h| h.eq_ignore_ascii_case("top")) { "top" } else { "bottom" };
        for ring in 0..op.thickness.max(1) {
            let (a0, a1, b0, b1) = (x0 + ring, x1 - ring, z0 + ring, z1 - ring);
            if a0 > a1 || b0 > b1 {
                break;
            }
            for x in self.range(a0, a1) {
                for z in self.range(b0, b1) {
                    let (sx, sz) = ((x == a1) as i32 - (x == a0) as i32, (z == b1) as i32 - (z == b0) as i32);
                    if sx == 0 && sz == 0 {
                        continue;
                    }
                    for l in 0..op.height.max(1) {
                        let state = spec.pick(x, y + l, z).to_string();
                        let id = base_id(&state).to_string();
                        let placed = if id.ends_with("_stairs") {
                            // direction of rise along x and z (inward = toward the centre)
                            let dirx = if sx == 0 { None } else if (sx > 0) != inward { Some("east") } else { Some("west") };
                            let dirz = if sz == 0 { None } else if (sz > 0) != inward { Some("south") } else { Some("north") };
                            let (facing, shape) = match (dirx, dirz) {
                                (Some(fx), Some(fz)) => stair_corner(fx, fz),
                                (Some(fx), None) => (fx, "straight"),
                                (None, Some(fz)) => (fz, "straight"),
                                _ => continue,
                            };
                            with_props(&state, &format!("facing={facing},half={half},shape={shape}"))
                        } else if id.ends_with("_slab") {
                            with_props(&state, &format!("type={half}"))
                        } else {
                            state
                        };
                        self.put(x, y + l, z, &placed);
                    }
                }
            }
        }
    }

    /// Staircase run: `height` steps climbing toward `facing` (the direction you walk uphill) from (x,y,z),
    /// `width` blocks wide, with solid fill underneath so nothing floats. `block` is a stairs block.
    fn stairs(&mut self, plan: &Plan, op: &Op, spec: &Spec) {
        let dir = op.facing.as_deref().unwrap_or("south").trim().to_ascii_lowercase();
        let (dx, dz, face, side) = match dir.as_str() {
            "north" => (0, -1, "north", (1, 0)),
            "east" => (1, 0, "east", (0, 1)),
            "west" => (-1, 0, "west", (0, 1)),
            _ => (0, 1, "south", (1, 0)),
        };
        let fill = op.top_block.as_deref().and_then(|b| plan.resolve(b));
        let width = op.width.max(1);
        for i in 0..op.height.clamp(1, 64) {
            for w in 0..width {
                let (x, z) = (op.x + dx * i + side.0 * w, op.z + dz * i + side.1 * w);
                let y = op.y + i;
                let state = spec.pick(x, y, z).to_string();
                self.put(x, y, z, &with_props(&state, &format!("facing={face}")));
                let under = match &fill {
                    Some(f) => f.clone(),
                    None => spec.map(|s| {
                        let base = s.replace("_stairs", "");
                        let plural = format!("{base}s");
                        if crate::catalog::is_known(&base) || !crate::catalog::is_known(&plural) { base } else { plural }
                    }),
                };
                for yy in op.y..y {
                    self.put_spec(x, yy, z, &under);
                }
            }
            // flanking rails/walls, one block higher than the step they border
            if let Some(rail) = op.rail.as_deref().and_then(|b| plan.resolve(b)) {
                let y = op.y + i;
                for w in [-1, width] {
                    let (x, z) = (op.x + dx * i + side.0 * w, op.z + dz * i + side.1 * w);
                    for yy in op.y..=y + op.thickness.max(1) {
                        self.put_spec(x, yy, z, &rail);
                    }
                }
            }
        }
    }

    /// Seeded random per-cell operation inside a box: `place` blocks on top of existing surfaces (rubble,
    /// moss, flowers), `erode` exposed blocks away (weathering/ruins), or `replace` existing blocks (retexture).
    fn scatter(&mut self, op: &Op, spec: &Spec) {
        let (x0, x1) = minmax(op.x1, op.x2);
        let (y0, y1) = minmax(op.y1, op.y2);
        let (z0, z1) = minmax(op.z1, op.z2);
        let density = op.density.clamp(0.0, 1.0);
        let mode = op.mode.as_deref().unwrap_or("place").to_ascii_lowercase();
        let mut hits: Vec<(i32, i32, i32)> = Vec::new();
        for y in self.range(y0, y1) {
            for x in self.range(x0, x1) {
                for z in self.range(z0, z1) {
                    if crate::mix::unit_hash(op.seed, x, y, z) >= density {
                        continue;
                    }
                    let here = self.cells.contains_key(&(x, y, z));
                    let ok = match mode.as_str() {
                        "erode" => {
                            here && [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)]
                                .iter()
                                .any(|(dx, dy, dz)| !self.cells.contains_key(&(x + dx, y + dy, z + dz)))
                        }
                        "replace" => here,
                        _ => !here && self.cells.contains_key(&(x, y - 1, z)),
                    };
                    if ok {
                        hits.push((x, y, z));
                    }
                }
            }
        }
        // Applied after the scan so one scatter never cascades into itself.
        for (x, y, z) in hits {
            if mode == "erode" {
                self.rm(x, y, z);
            } else {
                self.put_spec(x, y, z, spec);
            }
        }
    }

    // ---- roofs -------------------------------------------------------------------------------

    fn roof_mats(&self, plan: &Plan, op: &Op) -> Option<RoofMats> {
        let stairs = plan.resolve(op.stair_block.as_deref().or(op.block.as_deref())?)?;
        let trim = op.trim_stair_block.as_deref().and_then(|b| plan.resolve(b));
        let ridge = match op.ridge_block.as_deref().and_then(|b| plan.resolve(b)) {
            Some(r) => r,
            None => stairs.map(slab_for),
        };
        let trim_ridge = if op.ridge_block.is_none() { trim.as_ref().map(|t| t.map(slab_for)) } else { None };
        let gable = match op.gable_block.as_deref().and_then(|b| plan.resolve(b)) {
            Some(g) => Some(g),
            None => Some(stairs.map(|s| default_gable_block(base_id(s)))),
        };
        Some(RoofMats { stairs, trim, ridge, trim_ridge, gable, eave: op.eave_trim.unwrap_or(true) })
    }

    fn put_roof(&mut self, along_x: bool, along: i32, y: i32, across: i32, spec: &Spec, props: Option<&str>) {
        let (x, z) = if along_x { (along, across) } else { (across, along) };
        let state = spec.pick(x, y, z).to_string();
        match props {
            Some(p) => self.put(x, y, z, &with_props(&state, p)),
            None => self.put(x, y, z, &state),
        }
    }

    fn put_roof_if_empty(&mut self, along_x: bool, along: i32, y: i32, across: i32, spec: &Spec, props: Option<&str>) {
        let (x, z) = if along_x { (along, across) } else { (across, along) };
        if !self.cells.contains_key(&(x, y, z)) {
            self.put_roof(along_x, along, y, across, spec, props);
        }
    }

    fn gable_roof(&mut self, plan: &Plan, op: &Op) {
        let Some(m) = self.roof_mats(plan, op) else { return };
        let (min_x, max_x) = minmax(op.x1, op.x2);
        let (min_z, max_z) = minmax(op.z1, op.z2);
        let base_y = if op.y != 0 { op.y } else { op.y1 };
        let rax = op.axis.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("x"));
        let span = if rax { max_z - min_z } else { max_x - min_x };
        let (len_min, len_max) = if rax { (min_x, max_x) } else { (min_z, max_z) };
        let (side_min, side_max) = if rax { (min_z, max_z) } else { (min_x, max_x) };
        let (up_min, up_max) = if rax { ("south", "north") } else { ("east", "west") };
        for s in 0..=span / 2 {
            let y = base_y + s;
            let (low, high) = (side_min + s, side_max - s);
            for l in len_min..=len_max {
                let edge = l == len_min || l == len_max;
                let stairs = if edge { m.trim.as_ref().unwrap_or(&m.stairs) } else { &m.stairs };
                if low == high {
                    let ridge = if edge { m.trim_ridge.as_ref().unwrap_or(&m.ridge) } else { &m.ridge };
                    self.put_roof(rax, l, y, low, ridge, None);
                    continue;
                }
                self.put_roof(rax, l, y, low, stairs, Some(&format!("facing={up_min}")));
                self.put_roof(rax, l, y, high, stairs, Some(&format!("facing={up_max}")));
                if edge && m.eave && s >= 1 {
                    let under = m.trim.as_ref().unwrap_or(&m.stairs);
                    self.put_roof_if_empty(rax, l, y - 1, low, under, Some(&format!("facing={up_max},half=top")));
                    self.put_roof_if_empty(rax, l, y - 1, high, under, Some(&format!("facing={up_min},half=top")));
                }
                if let Some(g) = &m.gable {
                    if l == len_min + 1 || l == len_max - 1 {
                        for c in low + 1..high {
                            self.put_roof_if_empty(rax, l, y, c, g, None);
                        }
                    }
                }
            }
        }
    }

    fn lean_to_roof(&mut self, plan: &Plan, op: &Op) {
        let Some(m) = self.roof_mats(plan, op) else { return };
        let (min_x, max_x) = minmax(op.x1, op.x2);
        let (min_z, max_z) = minmax(op.z1, op.z2);
        let base_y = if op.y != 0 { op.y } else { op.y1 };
        let low = op.facing.as_deref().unwrap_or("south").trim().to_ascii_lowercase();
        let rows_along_x = low == "north" || low == "south";
        let up = match low.as_str() {
            "north" => "south",
            "east" => "west",
            "west" => "east",
            _ => "north",
        };
        let depth = if rows_along_x { max_z - min_z + 1 } else { max_x - min_x + 1 };
        let (w_min, w_max) = if rows_along_x { (min_x, max_x) } else { (min_z, max_z) };
        for r in 0..depth {
            let y = base_y + r;
            let row = match low.as_str() {
                "north" => min_z + r,
                "east" => max_x - r,
                "west" => min_x + r,
                _ => max_z - r,
            };
            for wv in w_min..=w_max {
                let edge = wv == w_min || wv == w_max;
                let stairs = if edge { m.trim.as_ref().unwrap_or(&m.stairs) } else { &m.stairs };
                self.put_roof(rows_along_x, wv, y, row, stairs, Some(&format!("facing={up}")));
                if edge && m.eave && r >= 1 {
                    let under = m.trim.as_ref().unwrap_or(&m.stairs);
                    self.put_roof_if_empty(rows_along_x, wv, y - 1, row, under, Some(&format!("facing={low},half=top")));
                }
                if let Some(g) = &m.gable {
                    if r >= 1 && (wv == w_min + 1 || wv == w_max - 1) {
                        for fy in base_y..y {
                            self.put_roof_if_empty(rows_along_x, wv, fy, row, g, None);
                        }
                    }
                }
            }
        }
    }

    // ---- output ------------------------------------------------------------------------------

    pub fn into_grid(self) -> Option<Grid> {
        if self.cells.is_empty() {
            return None;
        }
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for &(x, y, z) in self.cells.keys() {
            for (i, v) in [x, y, z].into_iter().enumerate() {
                lo[i] = lo[i].min(v);
                hi[i] = hi[i].max(v);
            }
        }
        let size = [(hi[0] - lo[0] + 1) as usize, (hi[1] - lo[1] + 1) as usize, (hi[2] - lo[2] + 1) as usize];
        let mut data = vec![u32::MAX; size[0] * size[1] * size[2]];
        for (&(x, y, z), &id) in &self.cells {
            let (ix, iy, iz) = ((x - lo[0]) as usize, (y - lo[1]) as usize, (z - lo[2]) as usize);
            data[iy * size[0] * size[2] + iz * size[0] + ix] = id;
        }
        // Remap interned ids to a compact palette in scan order (deterministic output).
        let mut remap: Vec<u32> = vec![u32::MAX; self.names.len()];
        let mut palette = vec!["minecraft:air".to_string()];
        for cell in data.iter_mut() {
            if *cell == u32::MAX {
                *cell = 0;
                continue;
            }
            let old = *cell as usize;
            if remap[old] == u32::MAX {
                remap[old] = palette.len() as u32;
                palette.push(self.names[old].clone());
            }
            *cell = remap[old];
        }
        Some(Grid { origin: lo, size, palette, data })
    }
}

struct RoofMats {
    stairs: Spec,
    trim: Option<Spec>,
    ridge: Spec,
    trim_ridge: Option<Spec>,
    gable: Option<Spec>,
    eave: bool,
}

fn slab_for(state: &str) -> String {
    base_id(state).replace("_stairs", "_slab")
}

/// Full block matching a stair material: spruce_stairs → spruce_planks, stone_brick_stairs → stone_bricks.
fn default_gable_block(stair_base: &str) -> String {
    let id = stair_base.strip_suffix("_stairs").unwrap_or(stair_base);
    let name = id.split_once(':').map_or(id, |(_, n)| n);
    const WOODS: [&str; 12] = [
        "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak", "bamboo", "crimson",
        "warped",
    ];
    if WOODS.contains(&name) {
        return format!("minecraft:{name}_planks");
    }
    if name.ends_with("brick") || name.ends_with("tile") {
        return format!("minecraft:{name}s");
    }
    block::with_namespace(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(json: &str) -> Plan {
        Plan::from_text(json).unwrap()
    }

    #[test]
    fn box_walls_and_air_carving() {
        let p = plan(
            r#"{"palette":{"S":"stone","A":"air"},"ops":[
              {"type":"box","block":"S","x1":0,"y1":0,"z1":0,"x2":4,"y2":0,"z2":4},
              {"type":"walls","block":"S","x1":0,"y1":1,"z1":0,"x2":4,"y2":3,"z2":4},
              {"type":"set","block":"A","x":2,"y":1,"z":0}]}"#,
        );
        let w = World::compile(&p, Limits::default());
        assert_eq!(w.len(), 25 + 16 * 3 - 1);
        let g = w.into_grid().unwrap();
        assert_eq!(g.size, [5, 4, 5]);
        assert_eq!(g.palette, vec!["minecraft:air", "minecraft:stone"]);
    }

    #[test]
    fn max_blocks_truncates() {
        let p = plan(r#"{"ops":[{"type":"box","block":"stone","x1":0,"y1":0,"z1":0,"x2":9,"y2":9,"z2":9}]}"#);
        let w = World::compile(&p, Limits { max_blocks: 100, bound: 256 });
        assert_eq!(w.len(), 100);
        assert!(w.truncated);
    }

    #[test]
    fn gable_roof_has_stairs_and_gables() {
        let p = plan(
            r#"{"ops":[{"type":"gable_roof","x1":-3,"z1":-3,"x2":3,"z2":3,"y":4,"axis":"x",
                "stairBlock":"spruce_stairs","trimStairBlock":"dark_oak_stairs"}]}"#,
        );
        let g = World::compile(&p, Limits::default()).into_grid().unwrap();
        let mats = g.materials();
        assert!(mats.iter().any(|(b, _)| b == "minecraft:spruce_stairs"));
        assert!(mats.iter().any(|(b, _)| b == "minecraft:dark_oak_stairs"));
        assert!(mats.iter().any(|(b, _)| b == "minecraft:spruce_planks"));
        assert!(g.palette.iter().any(|s| s.contains("facing=south")));
    }

    #[test]
    fn arch_spire_scatter() {
        let p = plan(
            r#"{"ops":[
              {"type":"arch","block":"stone","x1":0,"y1":3,"z1":0,"x2":8,"y2":3,"z2":0,"thickness":2,"width":2},
              {"type":"spire","block":"deepslate","x":20,"y":0,"z":0,"radius":4,"radius2":0,"height":12},
              {"type":"box","block":"stone","x1":30,"y1":0,"z1":0,"x2":34,"y2":4,"z2":4},
              {"type":"scatter","mode":"erode","x1":30,"y1":0,"z1":0,"x2":34,"y2":4,"z2":4,"density":0.5,"seed":7}]}"#,
        );
        let w = World::compile(&p, Limits::default());
        let g = w.into_grid().unwrap();
        let spire_top = (0..g.size[0]).any(|x| (0..g.size[2]).any(|z| g.at(x, g.size[1] - 1, z) != 0));
        assert!(spire_top);
        let mats = g.materials();
        let stone = mats.iter().find(|m| m.0 == "minecraft:stone").unwrap().1;
        assert!(stone > 20 && stone < 125 + 40, "arch + eroded box, got {stone}");
        let w2 = World::compile(&p, Limits::default());
        assert_eq!(w2.len(), g.block_count(), "scatter is deterministic");
    }

    #[test]
    fn terrain_stairs_jag_styles() {
        let count = |json: &str| World::compile(&plan(json), Limits::default()).len();
        // terrain: hill rises above y, crater carves below it, both deterministic
        let hill = count(r#"{"ops":[{"type":"terrain","block":"dirt","topBlock":"grass_block","style":"hill","x1":-10,"z1":-10,"x2":10,"z2":10,"y":0,"y1":-2,"height":6,"seed":3}]}"#);
        let flat = count(r#"{"ops":[{"type":"box","block":"dirt","x1":-10,"y1":-2,"z1":-10,"x2":10,"y2":0,"z2":10}]}"#);
        assert!(hill > flat, "hill {hill} vs flat {flat}");
        let crater = count(r#"{"ops":[{"type":"box","block":"dirt","x1":-10,"y1":-6,"z1":-10,"x2":10,"y2":0,"z2":10},
            {"type":"terrain","block":"dirt","style":"crater","x1":-10,"z1":-10,"x2":10,"z2":10,"y":0,"y1":-6,"height":4}]}"#);
        assert!(crater < 21 * 21 * 7);
        // stairs: filled underneath, climbs `height`
        let w = World::compile(&plan(r#"{"ops":[{"type":"stairs","block":"stone_stairs","x":0,"y":0,"z":0,"facing":"north","height":4,"width":3}]}"#), Limits::default());
        let g = w.into_grid().unwrap();
        assert_eq!(g.size[1], 4);
        assert!(g.palette.iter().any(|s| s.contains("stone_stairs") && s.contains("facing=north")));
        assert!(g.materials().iter().any(|(b, _)| b == "minecraft:stone"));
        // jagged spire differs from smooth, same seed is stable; arch styles differ
        let smooth = r#"{"type":"spire","block":"stone","x":0,"y":0,"z":0,"radius":5,"height":20}"#;
        let jag = r#"{"type":"spire","block":"stone","x":0,"y":0,"z":0,"radius":5,"height":20,"jag":1.5,"curve":1.6,"leanX":3,"seed":9}"#;
        let (a, b) = (count(&format!("{{\"ops\":[{smooth}]}}")), count(&format!("{{\"ops\":[{jag}]}}")));
        assert_ne!(a, b);
        assert_eq!(b, count(&format!("{{\"ops\":[{jag}]}}")));
        let arch = |st: &str| count(&format!(r#"{{"ops":[{{"type":"arch","block":"stone","style":"{st}","x1":0,"y1":0,"z1":0,"x2":10,"z2":0,"height":8,"thickness":2,"width":2}}]}}"#));
        assert!(arch("stepped") > arch("round") && arch("round") > arch("pointed"));
        let rag = count(r#"{"ops":[{"type":"walls","block":"stone","x1":0,"y1":0,"z1":0,"x2":12,"y2":8,"z2":12,"ragged":5,"seed":2}]}"#);
        assert!(rag < count(r#"{"ops":[{"type":"walls","block":"stone","x1":0,"y1":0,"z1":0,"x2":12,"y2":8,"z2":12}]}"#));
    }

    #[test]
    fn symmetry_repeat_patterns_pyramids() {
        let compile = |json: &str| World::compile(&plan(json), Limits::default());
        // sym xz mirrors a stair into 4 quadrants with mirrored facings
        let w = compile(r#"{"ops":[{"type":"set","block":"minecraft:oak_stairs[facing=east]","x":3,"y":0,"z":2,"sym":"xz"}]}"#);
        let g = w.into_grid().unwrap();
        assert_eq!(g.block_count(), 4);
        assert!(g.palette.iter().any(|s| s.contains("facing=west")) && g.palette.iter().any(|s| s.contains("facing=east")));
        // rot4 gives 4 copies at distinct positions
        assert_eq!(compile(r#"{"ops":[{"type":"set","block":"stone","x":3,"y":0,"z":1,"sym":"rot4"}]}"#).len(), 4);
        // sym keeps scatter-erode consistent: still deterministic and symmetric in count terms
        let a = compile(r#"{"ops":[{"type":"box","block":"stone","x1":2,"y1":0,"z1":2,"x2":6,"y2":3,"z2":6,"sym":"xz"}]}"#).len();
        assert_eq!(a, 5 * 5 * 4 * 4);
        // repeat: linear + ring + explicit offsets
        assert_eq!(compile(r#"{"ops":[{"type":"repeat","count":5,"dx":4,"ops":[{"type":"box","block":"stone","x1":0,"y1":0,"z1":0,"x2":1,"y2":1,"z2":1}]}]}"#).len(), 40);
        assert_eq!(compile(r#"{"ops":[{"type":"repeat","count":6,"radius":20,"x":0,"z":0,"ops":[{"type":"set","block":"stone","x":0,"y":0,"z":0}]}]}"#).len(), 6);
        assert_eq!(compile(r#"{"ops":[{"type":"repeat","at":[[0,0],[10,0,10],[20,5]],"ops":[{"type":"set","block":"stone","x":0,"y":0,"z":0}]}]}"#).len(), 3);
        // pattern dots: 1 in 16 cells at period 4
        let w = compile(r#"{"ops":[{"type":"box","block":"stone","block2":"gold_block","pattern":"dots","period":4,"x1":0,"y1":0,"z1":0,"x2":15,"y2":0,"z2":15}]}"#);
        let g = w.into_grid().unwrap();
        assert_eq!(g.materials().iter().find(|m| m.0 == "minecraft:gold_block").unwrap().1, 16);
        // annulus has a hole; tiered spire has terraces; inverted pyramid with stair edges
        let ring = compile(r#"{"ops":[{"type":"cylinder","block":"stone","x":0,"y":0,"z":0,"radius":8,"radius2":5,"height":1}]}"#).len();
        let disc = compile(r#"{"ops":[{"type":"cylinder","block":"stone","x":0,"y":0,"z":0,"radius":8,"height":1}]}"#).len();
        assert!(ring < disc && ring > 40);
        let tiered = compile(r#"{"ops":[{"type":"pyramid","block":"stone","x":0,"y":0,"z":0,"radius":10,"radius2":2,"height":12,"tier":3}]}"#).into_grid().unwrap();
        let smooth = compile(r#"{"ops":[{"type":"pyramid","block":"stone","x":0,"y":0,"z":0,"radius":10,"radius2":2,"height":12}]}"#).into_grid().unwrap();
        assert!(tiered.block_count() > smooth.block_count());
        let inv = compile(r#"{"palette":{"S":"minecraft:stone_brick_stairs"},"ops":[{"type":"pyramid","block":"stone","stairBlock":"S","hollow":true,"x":0,"y":0,"z":0,"radius":1,"radius2":12,"height":12}]}"#).into_grid().unwrap();
        assert!(inv.palette.iter().any(|s| s.contains("half=top") && s.contains("stone_brick_stairs")));
        assert!(inv.palette.iter().any(|s| s.contains("shape=outer_")));
    }

    #[test]
    fn rims_rails_thick_shells_floors() {
        let compile = |json: &str| World::compile(&plan(json), Limits::default());
        // rim: ring of 8x8 -> 28 cells; outward stairs; corners get outer shapes
        let g = compile(r#"{"ops":[{"type":"rim","block":"stone_brick_stairs","x1":0,"z1":0,"x2":7,"z2":7,"y":0,"facing":"out","half":"top"}]}"#).into_grid().unwrap();
        assert_eq!(g.block_count(), 28);
        assert!(g.palette.iter().any(|s| s.contains("shape=outer_") && s.contains("half=top")));
        let n = g.palette.iter().filter(|s| s.contains("shape=outer_")).count();
        assert!(n >= 2 && n <= 4, "corner variants {n}");
        // two concentric rings of slabs
        let g = compile(r#"{"ops":[{"type":"rim","block":"stone_brick_slab","x1":0,"z1":0,"x2":9,"z2":9,"y":2,"thickness":2,"half":"top"}]}"#).into_grid().unwrap();
        assert_eq!(g.block_count(), 36 + 28);
        assert!(g.palette.iter().any(|s| s.contains("type=top")));
        // rails flank a staircase
        let with = compile(r#"{"ops":[{"type":"stairs","block":"stone_stairs","rail":"stone_brick_wall","x":0,"y":0,"z":0,"facing":"north","height":5,"width":3}]}"#).len();
        let without = compile(r#"{"ops":[{"type":"stairs","block":"stone_stairs","x":0,"y":0,"z":0,"facing":"north","height":5,"width":3}]}"#).len();
        assert!(with > without + 10);
        // thick hollow box + decks
        let thin = compile(r#"{"ops":[{"type":"hollow_box","block":"stone","x1":0,"y1":0,"z1":0,"x2":12,"y2":12,"z2":12}]}"#).len();
        let thick = compile(r#"{"ops":[{"type":"hollow_box","block":"stone","thickness":2,"x1":0,"y1":0,"z1":0,"x2":12,"y2":12,"z2":12}]}"#).len();
        let decks = compile(r#"{"ops":[{"type":"hollow_box","block":"stone","block2":"oak_planks","period":4,"thickness":2,"x1":0,"y1":0,"z1":0,"x2":12,"y2":12,"z2":12}]}"#).len();
        assert!(thick > thin && decks > thick);
        let walls2 = compile(r#"{"ops":[{"type":"walls","block":"stone","thickness":2,"x1":0,"y1":0,"z1":0,"x2":9,"y2":0,"z2":9}]}"#).len();
        assert_eq!(walls2, 100 - 36);
        // pyramid decks and tier bands
        let hollow = compile(r#"{"ops":[{"type":"pyramid","block":"stone","hollow":true,"x":0,"y":0,"z":0,"radius":12,"radius2":2,"height":13}]}"#).len();
        let decked = compile(r#"{"ops":[{"type":"pyramid","block":"stone","block2":"oak_planks","period":4,"hollow":true,"x":0,"y":0,"z":0,"radius":12,"radius2":2,"height":13}]}"#);
        assert!(decked.len() > hollow);
        let banded = compile(r#"{"ops":[{"type":"pyramid","block":"stone","block2":"gold_block","pattern":"tiers","tier":2,"period":2,"x":0,"y":0,"z":0,"radius":12,"radius2":2,"height":13}]}"#).into_grid().unwrap();
        assert!(banded.materials().iter().any(|m| m.0 == "minecraft:gold_block") && banded.materials().iter().any(|m| m.0 == "minecraft:stone"));
    }

    #[test]
    fn tile_repeats_motifs_on_floors_and_walls() {
        let compile = |json: &str| World::compile(&plan(json), Limits::default());
        // checker floor: exactly half the cells are the main block, half the field block
        let g = compile(r#"{"ops":[{"type":"tile","motif":"checker","block":"stone","block2":"gold_block","x1":0,"y1":0,"z1":0,"x2":9,"y2":0,"z2":9}]}"#).into_grid().unwrap();
        let m = g.materials();
        assert_eq!(m.iter().find(|x| x.0 == "minecraft:stone").unwrap().1, 50);
        assert_eq!(m.iter().find(|x| x.0 == "minecraft:gold_block").unwrap().1, 50);
        // wall on the z plane (auto axis): spiral lines only, no field block → fewer blocks than the area
        let w = compile(r#"{"ops":[{"type":"tile","motif":"spiral","period":9,"block":"deepslate","x1":0,"y1":0,"z1":0,"x2":17,"y2":8,"z2":0}]}"#);
        assert!(w.len() > 60 && w.len() < 18 * 9);
        // custom rows + legend + scale + gap
        let c = compile(r#"{"palette":{"A":"stone","B":"dirt"},"ops":[{"type":"tile","rows":["AB","BA"],"legend":{"A":"A","B":"B"},"scale":2,"gap":1,"x1":0,"y1":0,"z1":0,"x2":6,"y2":0,"z2":6}]}"#);
        assert_eq!(c.len(), 36, "7x7 minus the gap row and column");
    }

    #[test]
    fn sphere_and_cylinder_are_nonempty() {
        let p = plan(
            r#"{"ops":[{"type":"sphere","block":"glass","x":0,"y":5,"z":0,"radius":4,"hollow":true},
                       {"type":"cylinder","block":"stone","x":10,"y":0,"z":0,"radius":3,"height":8}]}"#,
        );
        assert!(World::compile(&p, Limits::default()).len() > 100);
    }
}
