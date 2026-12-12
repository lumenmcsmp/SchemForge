use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use schemforge::backend::{Attach, Backend, Kind};
use schemforge::builder::{self, Format};
use schemforge::store;
use schemforge::terrain::{Scan, Terrain};
use schemforge::claude;
use schemforge::export::DEFAULT_DATA_VERSION;
use schemforge::plan::Plan;
use schemforge::world::Limits;

#[derive(Parser)]
#[command(name = "schemforge", version, about = "Prompt → Minecraft schematic (.schem / .litematic)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum Fmt {
    Schem,
    Litematic,
    Both,
}

impl From<Fmt> for Format {
    fn from(f: Fmt) -> Format {
        match f {
            Fmt::Schem => Format::Schem,
            Fmt::Litematic => Format::Litematic,
            Fmt::Both => Format::Both,
        }
    }
}

#[derive(clap::Args)]
struct OutOpts {
    /// Base folder; every build is saved in its own `<timestamp>_<name>/` subfolder.
    #[arg(short, long, default_value = "out")]
    out: PathBuf,
    #[arg(short, long, value_enum, default_value = "both")]
    format: Fmt,
    #[arg(long, default_value_t = 500_000)]
    max_blocks: usize,
    #[arg(long, default_value_t = DEFAULT_DATA_VERSION)]
    data_version: i32,
}

#[derive(clap::Args)]
struct SourceOpts {
    /// Use the Anthropic API (needs ANTHROPIC_API_KEY) instead of your local Claude Code login.
    #[arg(long)]
    api: bool,
    /// Model (API: full id, default claude-opus-5-5; Claude Code: alias or id, default = its own default).
    #[arg(long)]
    model: Option<String>,
    /// Attach to the most recent Claude Code session in this directory (forked, original untouched).
    #[arg(long, conflicts_with_all = ["session", "api"])]
    attach: bool,
    /// Attach to a specific Claude Code session id (forked).
    #[arg(long, conflicts_with = "api")]
    session: Option<String>,
    /// Reference image(s) for the build (repeatable). Downscaled to ≤1568px before sending.
    #[arg(long, value_name = "FILE")]
    image: Vec<PathBuf>,
    /// Block set to build from, e.g. "deepslate, waxed copper" (otherwise detected from phrases like "using …" in the prompt).
    #[arg(long)]
    blocks: Option<String>,
    /// Terrain: `flat`, `demo` (simulated hills + river) or a path to a scan JSON.
    #[arg(long, default_value = "flat")]
    terrain: String,
    #[arg(long, default_value_t = 16000)]
    max_tokens: u32,
    /// Extra passes where compiler warnings are fed back to Claude (0 = off).
    #[arg(long, default_value_t = 2)]
    repair_rounds: usize,
    /// With a reference image: rounds where the model compares a render of its build to the reference and revises.
    #[arg(long, default_value_t = 1)]
    visual_rounds: usize,
}

impl SourceOpts {
    fn backend(&self) -> Result<Backend> {
        let mut b = self.backend_kind()?;
        for p in &self.image {
            b.images.push(schemforge::image_ref::load(p)?);
        }
        Ok(b)
    }

    fn backend_kind(&self) -> Result<Backend> {
        if self.api {
            let Ok(key) = std::env::var("ANTHROPIC_API_KEY") else { bail!("--api needs ANTHROPIC_API_KEY set") };
            return Ok(Backend::new(Kind::Api(claude::Client {
                api_key: key,
                model: self.model.clone().unwrap_or_else(|| claude::DEFAULT_MODEL.into()),
                max_tokens: self.max_tokens,
            })));
        }
        let attach = match (&self.session, self.attach) {
            (Some(id), _) => Attach::Session(id.clone()),
            (None, true) => Attach::Latest,
            _ => Attach::No,
        };
        Ok(Backend::new(Kind::ClaudeCode { model: self.model.clone(), attach, session: None }))
    }

    fn terrain(&self) -> Result<Terrain> {
        Ok(match self.terrain.as_str() {
            "flat" => Terrain::Flat,
            "demo" | "terrain" => Terrain::Scan(Scan::demo(1)),
            path => Terrain::Scan(Scan::load(std::path::Path::new(path))?),
        })
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Interactive demo: prompt box, flat/terrain modes, in-terminal preview.
    Demo {
        #[command(flatten)]
        s: SourceOpts,
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        #[arg(long, default_value_t = 500_000)]
        max_blocks: usize,
        /// Start the 3D viewer and open it in your browser right away (or use /view in the prompt).
        #[arg(long)]
        view: bool,
        #[arg(long, default_value_t = 8765)]
        port: u16,
    },
    /// Open a 3D viewer for a .schem, .litematic or plan .json file, or a build folder (e.g. out/latest).
    View {
        file: PathBuf,
        #[arg(long, default_value_t = 8765)]
        port: u16,
        /// Don't try to open a browser.
        #[arg(long)]
        no_open: bool,
    },
    /// Print stats of a .schem/.litematic/plan and render a textured preview PNG (for studying existing builds).
    Inspect {
        file: PathBuf,
        /// Output PNG (default: next to the file's name in the current directory).
        #[arg(long)]
        png: Option<PathBuf>,
        /// Longest image side in pixels.
        #[arg(long, default_value_t = 1500)]
        size: i32,
        /// Rotate the camera by n quarter turns (0-3) to see the other sides.
        #[arg(long, default_value_t = 0)]
        rot: usize,
        /// Also print a per-layer block count and a top-down view of the lowest ground layers.
        #[arg(long)]
        layers: bool,
        /// Print a top-down character map of layer y (legend below it).
        #[arg(long)]
        slice: Option<usize>,
        /// Compare the build's colour balance with a reference image.
        #[arg(long)]
        vs: Option<PathBuf>,
        /// Cutaway: drop every layer above this y index before rendering.
        #[arg(long)]
        cut_above: Option<usize>,
    },
    /// Compile a JSON build plan into schematic files (+ preview PNG).
    Compile { plan: PathBuf, #[command(flatten)] o: OutOpts },
    /// Ask Claude to design a build from a prompt, then compile it.
    Generate {
        prompt: String,
        #[command(flatten)]
        s: SourceOpts,
        #[command(flatten)]
        o: OutOpts,
    },
    /// List saved builds (newest first).
    List {
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        #[arg(short, default_value_t = 20)]
        n: usize,
    },
    /// Run as an MCP server over stdio (no API key needed; the host model writes the plan).
    Serve,
    /// List the built-in `tile` motifs with an ASCII preview of each.
    Motifs {
        /// Only motifs for this culture/style (maya, greek, egyptian, japanese, celtic, moorish…).
        #[arg(long)]
        culture: Option<String>,
        /// Print every motif's rows as JSON instead of previews.
        #[arg(long)]
        json: bool,
        /// Write a contact sheet PNG (each motif tiled 4x4).
        #[arg(long)]
        sheet: Option<PathBuf>,
    },
    /// Print the plan DSL guide (the system prompt).
    Guide,
}

fn finish_built(built: builder::Built, o: &OutOpts, plan_text: Option<&str>, meta: store::Meta) -> Result<()> {
    let t0 = Instant::now();
    let (dir, files) = store::save(&o.out, &built, plan_text, meta, o.format.into(), o.data_version)?;
    print!("{}", builder::summary(&built));
    println!("compiled+exported in {:?}", t0.elapsed());
    println!("saved in {}", dir.display());
    for f in files {
        println!("  → {}", f.display());
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Compile { plan, o } => {
            let text = std::fs::read_to_string(&plan).with_context(|| format!("reading {}", plan.display()))?;
            let built = builder::build(Plan::from_text(&text)?, Limits { max_blocks: o.max_blocks, ..Limits::default() })?;
            let meta = store::Meta::for_build(&built);
            finish_built(built, &o, Some(&text), meta)
        }
        Cmd::Demo { s, out, max_blocks, view, port } => schemforge::demo::Demo {
            backend: s.backend()?,
            terrain: s.terrain()?,
            out,
            rounds: s.repair_rounds,
            visual_rounds: s.visual_rounds,
            max_blocks,
            seed: 1,
            view_port: port,
            open_view: view,
            blocks_spec: s.blocks.clone(),
        }
        .run(),
        Cmd::Generate { prompt, s, o } => {
            let mut backend = s.backend()?;
            let terrain = s.terrain()?;
            let blocks = match &s.blocks {
                Some(spec) => Some(schemforge::catalog::BlockSet::from_spec(spec)),
                None => schemforge::catalog::BlockSet::from_prompt(&prompt),
            }
            .filter(|b| !b.ids.is_empty());
            eprintln!("backend: {} | terrain: {}  (Ctrl+C stops the model)", backend.describe(), terrain.label());
            if let Some(b) = &blocks {
                eprintln!("block set: {}", b.summary());
            }
            if !backend.images.is_empty() {
                eprintln!("reference images: {}", backend.images.len());
            }
            let context = schemforge::brief::context(&terrain, blocks.as_ref(), &backend.images);
            ctrlc::set_handler(schemforge::cancel::request)?;
            let visual = if backend.images.is_empty() { 0 } else { s.visual_rounds };
            let ref_hist = backend.images.first().and_then(|i| schemforge::colorstat::reference(&i.path));
            let mut ask = |m: &schemforge::repair::Messages, x: &[schemforge::image_ref::ImageData]| {
                let mut n = 0usize;
                let r = backend.ask(m, x, |t| {
                    n += t.matches("\"type\"").count();
                    eprint!("\r  planning… {n} ops");
                    let _ = std::io::stderr().flush();
                });
                eprintln!();
                r
            };
            let limits = Limits { max_blocks: o.max_blocks, ..Limits::default() };
            let res = schemforge::repair::run(
                &prompt, &context, o.max_blocks, s.repair_rounds, visual, ref_hist.as_deref(), limits, blocks.as_ref(), &mut ask, &mut |l| eprintln!("{l}"),
            );
            let (built, text) = match res {
                Err(e) if schemforge::cancel::is_cancel(&e) => {
                    eprintln!("stopped — the model was cancelled, nothing was built.");
                    return Ok(());
                }
                other => other?,
            };
            eprintln!("usage: {}", backend.usage);
            let mut meta = store::Meta::for_build(&built);
            meta.prompt = Some(prompt.clone());
            meta.terrain = terrain.label().to_string();
            meta.backend = backend.describe();
            meta.tokens = backend.usage;
            finish_built(built, &o, Some(&text), meta)
        }
        Cmd::Inspect { file, png, size, rot, layers, slice, vs, cut_above } => {
            let (name, mut grid) = schemforge::import::load(&store::viewable(&file))?;
            println!("{name}: {}x{}x{}, {} blocks, {} states", grid.size[0], grid.size[1], grid.size[2], grid.block_count(), grid.palette.len());
            for (b, n) in grid.materials().iter().take(30) {
                println!("{n:8}  {b}");
            }
            if layers {
                let [sx, sy, sz] = grid.size;
                for y in 0..sy {
                    let mut n = 0;
                    let (mut x0, mut x1, mut z0, mut z1) = (usize::MAX, 0, usize::MAX, 0);
                    for x in 0..sx {
                        for z in 0..sz {
                            if grid.at(x, y, z) != 0 {
                                n += 1;
                                x0 = x0.min(x);
                                x1 = x1.max(x);
                                z0 = z0.min(z);
                                z1 = z1.max(z);
                            }
                        }
                    }
                    if n > 0 {
                        println!("y={y:3}: {n:6} blocks, x {x0}..{x1} ({}), z {z0}..{z1} ({})", x1 - x0 + 1, z1 - z0 + 1);
                    } else {
                        println!("y={y:3}: empty");
                    }
                }
            }
            if let Some(y) = slice.filter(|y| *y < grid.size[1]) {
                let [sx, _, sz] = grid.size;
                let mut legend: Vec<(String, char)> = Vec::new();
                let glyphs: Vec<char> = "#abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789%&*+=~".chars().collect();
                for z in 0..sz {
                    let mut row = String::new();
                    for x in 0..sx {
                        let id = grid.at(x, y, z) as usize;
                        if id == 0 {
                            row.push('.');
                            continue;
                        }
                        let base = schemforge::block::base_id(&grid.palette[id]).trim_start_matches("minecraft:").to_string();
                        let c = match legend.iter().find(|l| l.0 == base) {
                            Some(l) => l.1,
                            None => {
                                let c = glyphs[legend.len() % glyphs.len()];
                                legend.push((base, c));
                                c
                            }
                        };
                        row.push(c);
                    }
                    println!("{row}");
                }
                for (b, c) in legend {
                    println!("{c} = {b}");
                }
            }
            if let Some(c) = cut_above {
                let [sx, sy, sz] = grid.size;
                for y in (c + 1)..sy {
                    for i in 0..sx * sz {
                        grid.data[y * sx * sz + i] = 0;
                    }
                }
            }
            for _ in 0..rot % 4 {
                grid = schemforge::world::rotate_y(&grid);
            }
            let img = if schemforge::render3d::available() {
                schemforge::render3d::render(&grid, schemforge::render3d::scale_for(&grid, size))
            } else {
                schemforge::preview::render(&grid, 8)
            };
            if let Some(r) = vs.as_deref().and_then(schemforge::colorstat::reference) {
                let (_, _, stats) = schemforge::preview::render_png_stats(&grid, 600)?;
                println!("{}", schemforge::colorstat::compare(&r, &stats));
            }
            let out = png.unwrap_or_else(|| PathBuf::from(format!("{}.png", builder::slug(&name))));
            img.save(&out)?;
            println!("preview → {}", out.display());
            Ok(())
        }
        Cmd::Motifs { culture, json, sheet } => {
            let names: Vec<&str> = match &culture {
                Some(c) => schemforge::motif::by_culture(c),
                None => schemforge::motif::NAMES.iter().map(|n| n.0).collect(),
            };
            if json {
                let m: std::collections::BTreeMap<&str, Vec<String>> = names
                    .iter()
                    .filter_map(|n| schemforge::motif::make(n, 0).map(|g| (*n, g.iter().map(|r| String::from_utf8_lossy(r).to_string()).collect())))
                    .collect();
                println!("{}", serde_json::to_string(&m)?);
                return Ok(());
            }
            if let Some(path) = sheet {
                let (cell, reps, cols) = (4u32, 4u32, 6u32);
                let grids: Vec<_> = names.iter().filter_map(|n| schemforge::motif::make(n, 0)).collect();
                let tile_px = grids.iter().map(|g| g[0].len().max(g.len()) as u32 * cell * reps).max().unwrap_or(64) + 12;
                let rows = (grids.len() as u32 + cols - 1) / cols;
                let mut img = image::RgbImage::from_pixel(cols * tile_px, rows * tile_px, image::Rgb([20, 20, 24]));
                for (i, g) in grids.iter().enumerate() {
                    let (ox, oy) = ((i as u32 % cols) * tile_px + 6, (i as u32 / cols) * tile_px + 6);
                    let (h, w) = (g.len() as u32, g[0].len() as u32);
                    for y in 0..h * reps {
                        for x in 0..w * reps {
                            let c = g[(y % h) as usize][(x % w) as usize];
                            let col = match c { b'#' => [200, 110, 70], b'+' => [90, 170, 150], _ => [58, 58, 64] };
                            for py in 0..cell {
                                for px in 0..cell {
                                    img.put_pixel(ox + x * cell + px, oy + y * cell + py, image::Rgb(col));
                                }
                            }
                        }
                    }
                }
                img.save(&path)?;
                println!("sheet → {} (row-major: {})", path.display(), names.join(", "));
                return Ok(());
            }
            for n in names {
                let (name, cult, desc) = schemforge::motif::NAMES.iter().find(|x| x.0 == n).unwrap();
                println!("{name} [{cult}] — {desc}");
                if let Some(g) = schemforge::motif::make(name, 0) {
                    for row in g {
                        println!("  {}", row.iter().map(|c| if *c == b'#' { "██" } else if *c == b'+' { "▒▒" } else { "· " }).collect::<String>());
                    }
                }
                println!();
            }
            Ok(())
        }
        Cmd::View { file, port, no_open } => {
            let (name, grid) = schemforge::import::load(&store::viewable(&file))?;
            let v = schemforge::viewer::Viewer::start(port)?;
            v.set(&name, &grid);
            println!("{} — {}x{}x{}, {} blocks\nviewer: {}  (Ctrl+C to stop)", name, grid.size[0], grid.size[1], grid.size[2], grid.block_count(), v.url);
            if !no_open {
                v.open_in_browser();
            }
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        }
        Cmd::List { out, n } => {
            let all = store::list(&out);
            if all.is_empty() {
                println!("no builds in {}", out.display());
            }
            for (d, m) in all.iter().take(n) {
                println!("{}", store::describe(d, m));
            }
            Ok(())
        }
        Cmd::Serve => schemforge::mcp::serve(),
        Cmd::Guide => {
            print!("{}", claude::GUIDE);
            Ok(())
        }
    }
}
