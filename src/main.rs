use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use schemforge::builder::{self, Format};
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
    #[arg(short, long, default_value = "out")]
    out: PathBuf,
    #[arg(short, long, value_enum, default_value = "both")]
    format: Fmt,
    #[arg(long, default_value_t = 500_000)]
    max_blocks: usize,
    #[arg(long, default_value_t = DEFAULT_DATA_VERSION)]
    data_version: i32,
}

#[derive(Subcommand)]
enum Cmd {
    /// Compile a JSON build plan into schematic files (+ preview PNG).
    Compile { plan: PathBuf, #[command(flatten)] o: OutOpts },
    /// Ask Claude to design a build from a prompt, then compile it. Needs ANTHROPIC_API_KEY.
    Generate {
        prompt: String,
        #[arg(long, default_value = claude::DEFAULT_MODEL)]
        model: String,
        #[arg(long, default_value_t = 16000)]
        max_tokens: u32,
        /// Extra passes where compiler warnings (floating blocks, unsupported lanterns…) are fed back to Claude.
        #[arg(long, default_value_t = 2)]
        repair_rounds: usize,
        #[command(flatten)]
        o: OutOpts,
    },
    /// Run as an MCP server over stdio (no API key needed; the host model writes the plan).
    Serve,
    /// Print the plan DSL guide (the system prompt).
    Guide,
}

fn finish(plan: Plan, o: &OutOpts) -> Result<()> {
    finish_built(builder::build(plan, Limits { max_blocks: o.max_blocks, ..Limits::default() })?, o)
}

fn finish_built(built: builder::Built, o: &OutOpts) -> Result<()> {
    let t0 = Instant::now();
    let files = builder::write_files(&built, &o.out, o.format.into(), o.data_version)?;
    print!("{}", builder::summary(&built));
    println!("compiled+exported in {:?}", t0.elapsed());
    for f in files {
        println!("  → {}", f.display());
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Compile { plan, o } => {
            let text = std::fs::read_to_string(&plan).with_context(|| format!("reading {}", plan.display()))?;
            finish(Plan::from_text(&text)?, &o)
        }
        Cmd::Generate { prompt, model, max_tokens, repair_rounds, o } => {
            let Ok(key) = std::env::var("ANTHROPIC_API_KEY") else {
                bail!("set ANTHROPIC_API_KEY (or use `schemforge serve` as an MCP server, which needs no key)")
            };
            let client = claude::Client { api_key: &key, model: &model, max_tokens };
            let mut ask = |m: &schemforge::repair::Messages| {
                let mut n = 0usize;
                let r = client.complete(m, |t| {
                    n += t.matches("\"type\"").count();
                    eprint!("\r  planning… {n} ops");
                    let _ = std::io::stderr().flush();
                });
                eprintln!();
                r
            };
            let limits = Limits { max_blocks: o.max_blocks, ..Limits::default() };
            let (built, text) =
                schemforge::repair::run(&prompt, o.max_blocks, repair_rounds, limits, &mut ask, &mut |l| eprintln!("{l}"))?;
            std::fs::create_dir_all(&o.out)?;
            std::fs::write(o.out.join(format!("{}.plan.json", builder::slug(&built.plan.name))), &text)?;
            finish_built(built, &o)
        }
        Cmd::Serve => schemforge::mcp::serve(),
        Cmd::Guide => {
            print!("{}", claude::GUIDE);
            Ok(())
        }
    }
}
