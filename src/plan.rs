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
    pub palette: BTreeMap<String, String>,
    pub ops: Vec<Op>,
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
