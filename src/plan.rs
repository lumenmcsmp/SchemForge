//! The JSON build-plan DSL that Claude emits (primitives, not per-block coordinates).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::block::with_namespace;
use crate::mix::{is_mix, one, parse_mix, Spec};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub name: String,
    pub summary: String,
    /// Deliberately levitating build (floating islands, inverted pyramids): skips the floating-blocks check.
    pub floating: bool,
    pub palette: BTreeMap<String, String>,
    pub ops: Vec<Op>,
    /// Filled by `from_text`: required coordinates the model left out (they silently default to 0).
    #[serde(skip)]
    pub missing: Vec<String>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Op {
    /// box, walls, hollow_box, pillars, line, set, cylinder, sphere, gable_roof, lean_to_roof
    #[serde(rename = "type")]
    pub kind: String,
    pub block: Option<String>,
    pub x1: i32,
    pub y1: i32,
    pub z1: i32,
    pub x2: i32,
    pub y2: i32,
    pub z2: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub radius: i32,
    /// `spire`: radius at the top (default 0 = point).
    pub radius2: i32,
    pub height: i32,
    pub hollow: bool,
    /// `arch`: ring thickness (default 1) and extent perpendicular to the span (default 1).
    pub thickness: i32,
    pub width: i32,
    /// `spire`: round instead of square cross-section.
    pub round: bool,
    /// `scatter`: probability 0..1 per cell, RNG seed, and mode `place` (default) | `erode` | `replace`.
    pub density: f32,
    pub seed: u32,
    pub mode: Option<String>,
    /// `arch`: `round` (default) | `pointed` | `stepped` (squarish with chamfered corners). `terrain`: `noise` | `hill` | `plateau` | `crater` | `ridge`.
    pub style: Option<String>,
    /// `spire`: edge roughness in blocks (0 = smooth, 1 = rocky, 2 = very jagged); `curve` >1 = concave needle, <1 = bulbous (default 1);
    /// `leanX`/`leanZ` = total sideways shift of the top.
    pub jag: f32,
    pub curve: f32,
    pub lean_x: i32,
    pub lean_z: i32,
    /// `box`/`walls`: random per-column lowering of the top by up to this many blocks (broken wall tops).
    pub ragged: f32,
    /// `terrain`: surface layer block (e.g. grass_block) and noise feature size in blocks (default 8). `stairs`: optional fill block under the steps.
    pub top_block: Option<String>,
    pub scale: i32,
    /// Any op: replicate its result by symmetry about x=0 / z=0: `x`, `z`, `xz` (4 mirrored quadrants), `rot2`, `rot4`, `d4` (all 8).
    pub sym: Option<String>,
    /// `repeat`: sub-ops (defined where the FIRST copy goes) stamped at `at` offsets ([x,z] or [x,y,z]),
    /// or `count` copies stepped by `dx,dy,dz`, or `count` copies on a ring (`radius` around `x`,`z`, start `angle` degrees).
    pub ops: Vec<Op>,
    pub at: Vec<Vec<i32>>,
    pub count: i32,
    pub dx: i32,
    pub dy: i32,
    pub dz: i32,
    pub angle: f32,
    /// `box`/`walls`: second block + `pattern` (`checker`, `stripes_x`, `stripes_z`, `grid`, `dots`, `diag`, `layers`) with `period` (default 2).
    pub block2: Option<String>,
    pub pattern: Option<String>,
    pub period: i32,
    /// `spire`: terrace height in layers (1 = smooth slope, 3 = broad steps).
    pub tier: i32,
    /// `rim`: `in`/`out` = direction the stairs rise (default out); `half` = `top`|`bottom` for stairs/slabs. `stairs`: `rail` = flank block on both sides.
    pub half: Option<String>,
    pub rail: Option<String>,
    /// `tile`: motif name (see `schemforge motifs`) or custom `rows` of text with a `legend` (char → block); `period` = motif size,
    /// `scale` = cells per motif cell, `gap` = blank cells between tiles, `center` = symmetric about the region centre,
    /// `flip` = `u`|`v`|`uv` mirrors alternate tiles, `dx`/`dy` shift the pattern, `block3` = accent (`+`) material.
    pub motif: Option<String>,
    pub rows: Vec<String>,
    pub legend: BTreeMap<String, String>,
    pub gap: i32,
    pub center: bool,
    pub flip: Option<String>,
    pub block3: Option<String>,
    pub axis: Option<String>,
    pub facing: Option<String>,
    pub stair_block: Option<String>,
    pub ridge_block: Option<String>,
    pub gable_block: Option<String>,
    pub trim_stair_block: Option<String>,
    pub eave_trim: Option<bool>,
}

impl Plan {
    /// Parses a plan from raw model output (tolerates prose or code fences around the JSON object).
    pub fn from_text(raw: &str) -> anyhow::Result<Plan> {
        let t = raw.trim();
        let json = match (t.find('{'), t.rfind('}')) {
            (Some(a), Some(b)) if b > a => &t[a..=b],
            _ => anyhow::bail!("no JSON object found in plan text ({} bytes)", t.len()),
        };
        let mut plan: Plan = serde_json::from_str(json)?;
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(json) {
            plan.missing = missing_fields(v.get("ops"), "");
        }
        if plan.name.trim().is_empty() {
            plan.name = "Generated Build".into();
        }
        Ok(plan)
    }

    /// Resolves a palette key / literal block / `mix(...)` into a [`Spec`]; `None` if nothing usable.
    pub fn resolve(&self, key: &str) -> Option<Spec> {
        let key = key.trim();
        if key.is_empty() {
            return None;
        }
        let raw = self.palette.get(key).map(|s| s.trim()).unwrap_or(key);
        if is_mix(raw) {
            let entries = parse_mix(raw)
                .into_iter()
                .map(|(s, w)| {
                    let mapped = self.palette.get(&s).filter(|m| !is_mix(m)).map(|m| m.trim().to_string());
                    (with_namespace(&mapped.unwrap_or(s)), w)
                })
                .collect();
            Spec::mix(entries)
        } else {
            Some(one(raw))
        }
    }
}

fn required(kind: &str) -> &'static [&'static str] {
    match kind {
        "box" | "hollow_box" | "walls" | "pillars" | "line" | "scatter" => &["x1", "y1", "z1", "x2", "y2", "z2"],
        "terrain" => &["x1", "z1", "x2", "z2"],
        "tile" => &["x1", "y1", "z1", "x2", "y2", "z2"],
        "arch" => &["x1", "y1", "z1", "x2", "z2"],
        "cylinder" | "spire" | "pyramid" => &["x", "y", "z", "radius", "height"],
        "sphere" => &["x", "y", "z", "radius"],
        "stairs" => &["x", "y", "z", "height"],
        "set" => &["x", "y", "z"],
        "gable_roof" | "lean_to_roof" => &["x1", "z1", "x2", "z2"],
        _ => &[],
    }
}

/// Coordinates absent from the raw JSON (serde would silently default them to 0, e.g. a box with no `z2`).
fn missing_fields(ops: Option<&serde_json::Value>, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(arr) = ops.and_then(|o| o.as_array()) else { return out };
    for (i, op) in arr.iter().enumerate() {
        let kind = op.get("type").and_then(|t| t.as_str()).unwrap_or("").to_ascii_lowercase();
        let miss: Vec<&str> = required(&kind).iter().copied().filter(|k| op.get(*k).is_none()).collect();
        if !miss.is_empty() {
            out.push(format!("op #{prefix}{i} ({kind}) is missing {} — absent coordinates default to 0, so it does not span what you intended; give every coordinate explicitly", miss.join(", ")));
        }
        if kind == "repeat" {
            out.extend(missing_fields(op.get("ops"), &format!("{prefix}{i}.")));
        }
    }
    out
}
