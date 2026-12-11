//! Terrain context for builds. `Flat` is a featureless plain; `Scan` is a 21x21 heightmap + water mask
//! around the build anchor (loaded from JSON, or synthesised by [`Scan::demo`] until real world scanning exists).

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// The scan covers x,z in [-R, R] around the anchor.
pub const R: i32 = 10;
const N: usize = (2 * R + 1) as usize;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Scan {
    pub biome: String,
    /// Top solid block (e.g. `grass_block`).
    pub surface: String,
    /// `height[z + R][x + R]`: y of the top solid block, relative to the build anchor (flat ground = -1).
    pub height: Vec<Vec<i32>>,
    /// `water[z + R][x + R]`: surface covered by water.
    pub water: Vec<Vec<bool>>,
    /// Marks demo data so the model/user knows it isn't a real scan.
    pub simulated: bool,
}

impl Default for Scan {
    fn default() -> Self {
        Scan {
            biome: "plains".into(),
            surface: "minecraft:grass_block".into(),
            height: vec![vec![-1; N]; N],
            water: vec![vec![false; N]; N],
            simulated: false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Terrain {
    Flat,
    Scan(Scan),
}

impl Scan {
    pub fn load(path: &std::path::Path) -> Result<Scan> {
        let s: Scan = serde_json::from_str(&std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?)?;
        if s.height.len() != N || s.height.iter().any(|r| r.len() != N) || s.water.len() != N || s.water.iter().any(|r| r.len() != N) {
            bail!("terrain scan must be {N}x{N} (x,z in [-{R},{R}]) for both `height` and `water`");
        }
        Ok(s)
    }

    /// Deterministic rolling hills with a river, for exercising terrain mode.
    pub fn demo(seed: u32) -> Scan {
        let f = seed as f64 * 0.7;
        let raw = |x: i32, z: i32| 3.0 * ((x as f64 * 0.28 + f).sin() * (z as f64 * 0.22 - f).cos()) + 0.15 * x as f64;
        let h0 = raw(0, 0).round() as i32;
        let river_x = |z: i32| 6.0 + 2.0 * (z as f64 * 0.35 + f).sin();
        let mut s = Scan { simulated: true, ..Scan::default() };
        for z in -R..=R {
            for x in -R..=R {
                let mut h = raw(x, z).round() as i32 - h0 - 1;
                let in_river = (x as f64 - river_x(z)).abs() < 1.6;
                if in_river {
                    h = -4;
                }
                s.height[(z + R) as usize][(x + R) as usize] = h;
                s.water[(z + R) as usize][(x + R) as usize] = in_river;
            }
        }
        s
    }

    fn rel(&self, x: i32, z: i32) -> i32 {
        self.height[(z + R) as usize][(x + R) as usize] - self.height[R as usize][R as usize]
    }

    pub fn ascii_map(&self) -> String {
        let mut out = String::new();
        for z in -R..=R {
            for x in -R..=R {
                out.push(if x == 0 && z == 0 {
                    '@'
                } else if self.water[(z + R) as usize][(x + R) as usize] {
                    '~'
                } else {
                    match self.rel(x, z) {
                        d if d >= 2 => '^',
                        d if d <= -2 => 'v',
                        _ => '.',
                    }
                });
            }
            out.push('\n');
        }
        out
    }
}

impl Terrain {
    pub fn label(&self) -> &'static str {
        match self {
            Terrain::Flat => "flat",
            Terrain::Scan(s) if s.simulated => "terrain (simulated)",
            Terrain::Scan(_) => "terrain",
        }
    }

    /// Text appended to the build request.
    pub fn describe(&self) -> String {
        match self {
            Terrain::Flat => "TERRAIN: perfectly flat grass plain. The top of the ground is y=-1, so the floor layer is y=0. \
                              The whole x/z area is buildable."
                .into(),
            Terrain::Scan(s) => {
                let mut t = format!(
                    "TERRAIN SCAN{}: biome {}, surface {}. The anchor (0,0,0) is the block just above the surface at the center; \
                     NORTH=-Z, SOUTH=+Z, WEST=-X, EAST=+X. Map ('~' water, '.' level land, '^' >=2 higher, 'v' >=2 lower, '@' anchor), x from -{R} to {R} left to right, z from -{R} to {R} top to bottom:\n{}",
                    if s.simulated { " (simulated demo data)" } else { "" },
                    s.biome,
                    s.surface,
                    s.ascii_map()
                );
                t += "Heightmap (y of the top solid block, ground at the anchor is -1), rows z=-10..10:\n";
                for row in &s.height {
                    t += &row.iter().map(|h| format!("{h:>3}")).collect::<String>();
                    t += "\n";
                }
                t += "Fit the build to this terrain: extend foundations/stilts down to the local ground, never float over gaps, \
                      orient entrances toward dry land, and keep water crossings perpendicular to the channel.";
                t
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_scan_is_valid_and_has_water() {
        let s = Scan::demo(3);
        assert_eq!(s.height.len(), N);
        assert_eq!(s.height[R as usize][R as usize], -1, "anchor sits on ground level -1");
        let map = s.ascii_map();
        assert!(map.contains('~') && map.contains('@'));
        assert_eq!(map.lines().count(), N);
        assert!(Terrain::Scan(s).describe().contains("TERRAIN SCAN"));
    }

    #[test]
    fn rejects_wrong_dimensions() {
        let dir = std::env::temp_dir().join("sf-terrain-test.json");
        std::fs::write(&dir, r#"{"height":[[1,2],[3,4]],"water":[[false]]}"#).unwrap();
        assert!(Scan::load(&dir).is_err());
    }
}
