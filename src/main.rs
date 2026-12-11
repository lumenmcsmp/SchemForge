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
    /// Terrain: `flat`, `demo` (simulated hills + river) or a path to a scan JSON.
    #[arg(long, default_value = "flat")]
    terrain: String,
    #[arg(long, default_value_t = 16000)]
    max_tokens: u32,
    /// Extra passes where compiler warnings are fed back to Claude (0 = off).
    #[arg(long, default_value_t = 2)]
    repair_rounds: usize,
}

impl SourceOpts {
    fn backend(&self) -> Result<Backend> {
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
            max_blocks,
            seed: 1,
            view_port: port,
            open_view: view,
        }
        .run(),
        Cmd::Generate { prompt, s, o } => {
            let mut backend = s.backend()?;
            let terrain = s.terrain()?;
            eprintln!("backend: {} | terrain: {}  (Ctrl+C stops the model)", backend.describe(), terrain.label());
            ctrlc::set_handler(schemforge::cancel::request)?;
            let mut ask = |m: &schemforge::repair::Messages| {
                let mut n = 0usize;
                let r = backend.ask(m, |t| {
                    n += t.matches("\"type\"").count();
                    eprint!("\r  planning… {n} ops");
                    let _ = std::io::stderr().flush();
                });
                eprintln!();
                r
            };
            let limits = Limits { max_blocks: o.max_blocks, ..Limits::default() };
            let res = schemforge::repair::run(
                &prompt, &terrain.describe(), o.max_blocks, s.repair_rounds, limits, &mut ask, &mut |l| eprintln!("{l}"),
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
