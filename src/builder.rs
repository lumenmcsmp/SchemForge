//! Shared pipeline: plan text → compiled files + report. Used by CLI, generator and MCP server.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::export::{litematic, schem};
use crate::plan::Plan;
use crate::validate::{validate, Report};
use crate::world::{Grid, Limits, World};

pub struct Built {
    pub plan: Plan,
    pub grid: Grid,
    pub truncated: bool,
    pub report: Report,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Schem,
    Litematic,
    Both,
}

pub fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    let s = s.trim_matches('_').to_string();
    if s.is_empty() { "build".into() } else { s }
}

pub fn build(plan: Plan, limits: Limits) -> Result<Built> {
    build_with(plan, limits, None)
}

/// Like [`build`], additionally checking blocks against a user-requested block set.
pub fn build_with(plan: Plan, limits: Limits, allowed: Option<&crate::catalog::BlockSet>) -> Result<Built> {
    let world = World::compile(&plan, limits);
    let truncated = world.truncated;
    let Some(grid) = world.into_grid() else { bail!("plan produced no blocks (check op types and block names)") };
    let mut report = validate(&grid);
    if plan.floating {
        report.floating_blocks = 0;
        report.warnings.retain(|w| !w.contains("floating"));
    }
    report.warnings.extend(crate::catalog::check_blocks(&grid, allowed));
    report.warnings.extend(plan.missing.iter().cloned());
    report.warnings.extend(crate::plancheck::check(&plan));
    Ok(Built { plan, grid, truncated, report })
}

/// Writes the requested formats into `dir`, returning the created paths.
pub fn write_files(b: &Built, dir: &Path, format: Format, data_version: i32) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let stem = slug(&b.plan.name);
    let mut out = Vec::new();
    if matches!(format, Format::Schem | Format::Both) {
        let p = dir.join(format!("{stem}.schem"));
        std::fs::write(&p, schem::encode(&b.grid, &b.plan.name, data_version)?)?;
        out.push(p);
    }
    if matches!(format, Format::Litematic | Format::Both) {
        let p = dir.join(format!("{stem}.litematic"));
        std::fs::write(&p, litematic::encode(&b.grid, &b.plan.name, &b.plan.summary, data_version)?)?;
        out.push(p);
    }
    let png = dir.join(format!("{stem}.png"));
    std::fs::write(&png, crate::preview::render_png(&b.grid)?)?;
    out.push(png);
    Ok(out)
}

pub fn summary(b: &Built) -> String {
    let g = &b.grid;
    let mut s = format!(
        "{}: {}x{}x{} blocks, {} placed, {} block states\n",
        b.plan.name, g.size[0], g.size[1], g.size[2], g.block_count(), g.palette.len() - 1
    );
    if b.truncated {
        s += "WARNING: block limit reached, build truncated\n";
    }
    for w in &b.report.warnings {
        s += &format!("WARNING: {w}\n");
    }
    s += "Materials:\n";
    for (id, n) in g.materials().iter().take(15) {
        s += &format!("  {n:>6}  {id}\n");
    }
    s
}
