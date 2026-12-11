//! Block textures read from the user's own Minecraft client jar (never bundled or redistributed).
//! Set `SCHEMFORGE_TEXTURES=/path/to/client.jar` (or a resource-pack zip) to override auto-detection.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub struct Tex {
    /// Mip levels, level 0 = full size; every level is square `size >> level`.
    pub mips: Vec<(usize, Vec<[u8; 4]>)>,
}

impl Tex {
    fn from_rgba(w: usize, h: usize, px: Vec<[u8; 4]>) -> Tex {
        // Animated textures are tall strips: keep the first frame.
        let px = px[..w * w.min(h)].to_vec();
        let mut mips = vec![(w, px)];
        while mips.last().unwrap().0 > 1 {
            let (s, p) = mips.last().unwrap();
            let n = s / 2;
            let mut q = Vec::with_capacity(n * n);
            for y in 0..n {
                for x in 0..n {
                    let mut acc = [0u32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let t = p[(2 * y + dy) * s + 2 * x + dx];
                        let a = t[3] as u32;
                        acc[0] += t[0] as u32 * a;
                        acc[1] += t[1] as u32 * a;
                        acc[2] += t[2] as u32 * a;
                        acc[3] += a;
                    }
                    q.push(if acc[3] == 0 { [0, 0, 0, 0] } else { [(acc[0] / acc[3]) as u8, (acc[1] / acc[3]) as u8, (acc[2] / acc[3]) as u8, (acc[3] / 4) as u8] });
                }
            }
            mips.push((n, q));
        }
        Tex { mips }
    }

    /// Nearest-texel sample at `(u, v)` in 0..1, from the mip level suited to `texels_per_pixel`.
    pub fn sample(&self, u: f32, v: f32, texels_per_pixel: f32) -> [u8; 4] {
        let level = (texels_per_pixel.max(1.0).log2().floor() as usize).min(self.mips.len() - 1);
        let (s, p) = &self.mips[level];
        let x = ((u.clamp(0.0, 0.9999)) * *s as f32) as usize;
        let y = ((v.clamp(0.0, 0.9999)) * *s as f32) as usize;
        p[y * s + x]
    }

    pub fn full_opaque(&self) -> bool {
        self.mips[0].1.iter().all(|p| p[3] >= 250)
    }
}

pub struct Pack {
    zip: Mutex<zip::ZipArchive<std::fs::File>>,
    cache: Mutex<HashMap<String, Option<Arc<Tex>>>>,
    pub source: PathBuf,
}

impl Pack {
    pub fn open(path: &Path) -> Option<Pack> {
        let zip = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
        Some(Pack { zip: Mutex::new(zip), cache: Mutex::new(HashMap::new()), source: path.to_path_buf() })
    }

    /// Texture `textures/block/<name>.png` (name without extension), cached.
    pub fn block(&self, name: &str) -> Option<Arc<Tex>> {
        if let Some(t) = self.cache.lock().unwrap().get(name) {
            return t.clone();
        }
        let tex = self.load(&format!("assets/minecraft/textures/block/{name}.png"));
        self.cache.lock().unwrap().insert(name.to_string(), tex.clone());
        tex
    }

    fn load(&self, entry: &str) -> Option<Arc<Tex>> {
        let mut bytes = Vec::new();
        self.zip.lock().unwrap().by_name(entry).ok()?.read_to_end(&mut bytes).ok()?;
        let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?.to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        if w == 0 || h < w {
            return None;
        }
        Some(Arc::new(Tex::from_rgba(w, h, img.pixels().map(|p| p.0).collect())))
    }
}

fn version_key(p: &Path) -> Vec<u32> {
    p.to_string_lossy().split(|c: char| !c.is_ascii_digit()).filter_map(|s| s.parse().ok()).collect()
}

fn find_jar() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SCHEMFORGE_TEXTURES") {
        return Some(PathBuf::from(p));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let mut found: Vec<PathBuf> = Vec::new();
    let mut scan = |dir: PathBuf, depth: usize| {
        fn walk(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() && depth > 0 {
                    walk(&p, depth - 1, out);
                } else if p.extension().is_some_and(|x| x == "jar") && p.file_name().is_some_and(|n| n.to_string_lossy().contains("client") || n.to_string_lossy().starts_with("minecraft")) {
                    out.push(p);
                }
            }
        }
        walk(&dir, depth, &mut found);
    };
    scan(home.join(".local/share/PrismLauncher/libraries/com/mojang/minecraft"), 2);
    scan(home.join(".minecraft/versions"), 2);
    found.retain(|p| std::fs::metadata(p).map(|m| m.len() > 1_000_000).unwrap_or(false));
    found.sort_by_key(|p| version_key(p));
    found.pop()
}

/// The auto-detected texture pack, if any (opened once).
pub fn auto() -> Option<&'static Pack> {
    static PACK: OnceLock<Option<Pack>> = OnceLock::new();
    PACK.get_or_init(|| find_jar().and_then(|p| Pack::open(&p))).as_ref()
}
