//! Build directory system: every build gets its own `base/YYYYMMDD-HHMMSS_name/` folder, so nothing is ever
//! overwritten. Each folder holds the exports, the preview, the plan and a `meta.json` describing the run.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::builder::{self, Built, Format};
use crate::usage::Usage;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub name: String,
    pub created: String,
    pub prompt: Option<String>,
    pub terrain: String,
    pub backend: String,
    pub tokens: Usage,
    pub seconds: f64,
    pub size: [usize; 3],
    pub blocks: usize,
    pub warnings: Vec<String>,
    pub files: Vec<String>,
}

impl Meta {
    /// Fills the fields that come from the build itself; callers add prompt/backend/usage.
    pub fn for_build(b: &Built) -> Meta {
        let mut warnings = b.report.warnings.clone();
        if b.truncated {
            warnings.push("block limit reached, build truncated".into());
        }
        Meta {
            name: b.plan.name.clone(),
            created: chrono::Local::now().to_rfc3339(),
            size: b.grid.size,
            blocks: b.grid.block_count(),
            warnings,
            ..Meta::default()
        }
    }
}

/// Atomically claims a fresh directory `base/<timestamp>_<slug>` (adds `-2`, `-3`… on a same-second clash).
pub fn unique_dir(base: &Path, name: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(base).with_context(|| format!("creating {}", base.display()))?;
    let stem = format!("{}_{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), builder::slug(name));
    for n in 1u32.. {
        let dir = base.join(if n == 1 { stem.clone() } else { format!("{stem}-{n}") });
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("creating {}", dir.display())),
        }
    }
    unreachable!()
}

/// Saves a build into a new directory under `base`. `plan_text` is the raw model output when available.
/// Returns the directory and the files written inside it.
pub fn save(base: &Path, b: &Built, plan_text: Option<&str>, mut meta: Meta, format: Format, data_version: i32) -> Result<(PathBuf, Vec<PathBuf>)> {
    let dir = unique_dir(base, &b.plan.name)?;
    let mut files = builder::write_files(b, &dir, format, data_version)?;
    let plan_path = dir.join("plan.json");
    match plan_text {
        Some(t) => std::fs::write(&plan_path, t)?,
        None => std::fs::write(&plan_path, serde_json::to_string_pretty(&b.plan)?)?,
    }
    files.push(plan_path);
    meta.files = files.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
    meta.files.push("meta.json".into());
    std::fs::write(dir.join("meta.json"), serde_json::to_string_pretty(&meta)?)?;
    files.push(dir.join("meta.json"));
    update_latest(base, &dir);
    Ok((dir, files))
}

/// `base/latest` → newest build (best effort; symlinks may be unsupported).
fn update_latest(base: &Path, dir: &Path) {
    #[cfg(unix)]
    {
        let link = base.join("latest");
        let _ = std::fs::remove_file(&link);
        if let Some(name) = dir.file_name() {
            let _ = std::os::unix::fs::symlink(name, link);
        }
    }
    #[cfg(not(unix))]
    let _ = (base, dir);
}

/// Builds under `base`, newest first.
pub fn list(base: &Path) -> Vec<(PathBuf, Meta)> {
    let Ok(rd) = std::fs::read_dir(base) else { return Vec::new() };
    let mut v: Vec<(PathBuf, Meta)> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let meta: Meta = serde_json::from_str(&std::fs::read_to_string(e.path().join("meta.json")).ok()?).ok()?;
            Some((e.path(), meta))
        })
        .collect();
    v.sort_by(|a, b| b.0.file_name().cmp(&a.0.file_name()));
    v
}

pub fn describe(dir: &Path, m: &Meta) -> String {
    let id = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let prompt = m.prompt.as_deref().unwrap_or("(compiled plan)");
    let prompt: String = prompt.chars().take(60).collect();
    format!(
        "{id}  {}x{}x{} {:>5} blocks  {}{}\n    “{prompt}”",
        m.size[0], m.size[1], m.size[2], m.blocks,
        if m.tokens.is_empty() { String::new() } else { format!("{} · ", m.tokens) },
        if m.warnings.is_empty() { "clean".to_string() } else { format!("{} warning(s)", m.warnings.len()) },
    )
}

/// A build directory (or `latest`) → the file the viewer should open.
pub fn viewable(path: &Path) -> PathBuf {
    if !path.is_dir() {
        return path.to_path_buf();
    }
    for ext in ["litematic", "schem", "json"] {
        let found = std::fs::read_dir(path).ok().and_then(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == ext) && p.file_name().is_some_and(|n| n != "meta.json"))
                .min()
        });
        if let Some(f) = found {
            return f;
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::DEFAULT_DATA_VERSION;
    use crate::plan::Plan;
    use crate::world::Limits;

    fn built() -> Built {
        builder::build(Plan::from_text(include_str!("../examples/cottage.json")).unwrap(), Limits::default()).unwrap()
    }

    #[test]
    fn builds_never_overwrite_each_other() {
        let base = std::env::temp_dir().join(format!("sf-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let b = built();
        let dirs: Vec<PathBuf> = (0..3)
            .map(|i| {
                let mut m = Meta::for_build(&b);
                m.prompt = Some(format!("prompt {i}"));
                save(&base, &b, Some("{}"), m, Format::Both, DEFAULT_DATA_VERSION).unwrap().0
            })
            .collect();
        assert_eq!(dirs.iter().collect::<std::collections::HashSet<_>>().len(), 3, "three distinct dirs");
        for d in &dirs {
            for f in ["mossy_test_cottage.schem", "mossy_test_cottage.litematic", "mossy_test_cottage.png", "plan.json", "meta.json"] {
                assert!(d.join(f).exists(), "{} missing in {}", f, d.display());
            }
        }
        let listed = list(&base);
        assert_eq!(listed.len(), 3);
        assert!(listed[0].0.file_name() >= listed[2].0.file_name(), "newest first");
        assert!(viewable(&dirs[0]).extension().is_some_and(|e| e == "litematic"));
        #[cfg(unix)]
        assert!(base.join("latest").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
