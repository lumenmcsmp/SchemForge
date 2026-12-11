//! `mix(id:weight, ...)` deterministic block texturing, resolved once per op.

use crate::block;

#[derive(Clone, Debug)]
pub enum Spec {
    One(String),
    Mix { entries: Vec<(String, u32)>, total: u32 },
}

pub fn is_mix(s: &str) -> bool {
    let t = s.trim();
    t.len() > 5 && t[..4].eq_ignore_ascii_case("mix(") && t.ends_with(')')
}

/// Splits on commas outside `[...]`.
fn split_top_level(body: &str) -> Vec<&str> {
    let (mut depth, mut start) = (0i32, 0usize);
    let mut parts = Vec::new();
    for (i, c) in body.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth = (depth - 1).max(0),
            ',' if depth == 0 => {
                parts.push(&body[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[start..]);
    parts
}

/// Parses `mix(a:5,b:3,c)`; malformed or zero-weight entries are skipped.
pub fn parse_mix(spec: &str) -> Vec<(String, u32)> {
    if !is_mix(spec) {
        return Vec::new();
    }
    let t = spec.trim();
    let body = &t[4..t.len() - 1];
    let mut out = Vec::new();
    for part in split_top_level(body) {
        let mut p = part.trim();
        let mut weight = 1u32;
        if let Some((head, tail)) = p.rsplit_once(':') {
            if (1..=4).contains(&tail.len()) && tail.bytes().all(|b| b.is_ascii_digit()) {
                weight = tail.parse().unwrap_or(0);
                p = head.trim();
            }
        }
        if p.is_empty() || weight == 0 || is_mix(p) {
            continue;
        }
        out.push((p.to_string(), weight));
    }
    out
}

impl Spec {
    pub fn mix(entries: Vec<(String, u32)>) -> Option<Spec> {
        if entries.is_empty() {
            return None;
        }
        let total = entries.iter().map(|e| e.1).sum();
        Some(Spec::Mix { entries, total })
    }

    /// Concrete state for a cell; mixes pick by a position hash so output is reproducible.
    pub fn pick(&self, x: i32, y: i32, z: i32) -> &str {
        match self {
            Spec::One(s) => s,
            Spec::Mix { entries, total } => {
                let mut h = (x as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                    ^ (y as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
                    ^ (z as i64 as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
                h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                h ^= h >> 31;
                let mut roll = (h % *total as u64) as i64;
                for (s, w) in entries {
                    roll -= *w as i64;
                    if roll < 0 {
                        return s;
                    }
                }
                &entries[entries.len() - 1].0
            }
        }
    }

    pub fn map(&self, f: impl Fn(&str) -> String) -> Spec {
        match self {
            Spec::One(s) => Spec::One(f(s)),
            Spec::Mix { entries, total } => Spec::Mix {
                entries: entries.iter().map(|(s, w)| (f(s), *w)).collect(),
                total: *total,
            },
        }
    }

    pub fn first(&self) -> &str {
        match self {
            Spec::One(s) => s,
            Spec::Mix { entries, .. } => &entries[0].0,
        }
    }
}

/// Deterministic hash of a position and seed into [0, 1).
pub fn unit_hash(seed: u32, x: i32, y: i32, z: i32) -> f32 {
    let mut h = (seed as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93)
        ^ (x as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (z as i64 as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 31;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

pub fn one(s: &str) -> Spec {
    Spec::One(block::with_namespace(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_weights_and_states() {
        let m = parse_mix("mix(minecraft:stone_bricks:4,minecraft:oak_stairs[facing=east,half=top]:2,cobblestone)");
        assert_eq!(m.len(), 3);
        assert_eq!(m[0], ("minecraft:stone_bricks".into(), 4));
        assert_eq!(m[1].1, 2);
        assert_eq!(m[2].1, 1);
    }

    #[test]
    fn pick_is_deterministic_and_weighted() {
        let s = Spec::mix(vec![("a".into(), 9), ("b".into(), 1)]).unwrap();
        assert_eq!(s.pick(3, 4, 5), s.pick(3, 4, 5));
        let a = (0..1000).filter(|i| s.pick(*i, 0, 0) == "a").count();
        assert!(a > 800 && a < 980, "a={a}");
    }
}
