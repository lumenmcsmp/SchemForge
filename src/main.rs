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
        #[command(flatten)]
        o: OutOpts,
    },
    /// Run as an MCP server over stdio (no API key needed; the host model writes the plan).
    Serve,
    /// Print the plan DSL guide (the system prompt).
    Guide,
}

fn finish(plan: Plan, o: &OutOpts) -> Result<()> {
    let t0 = Instant::now();
    let built = builder::build(plan, Limits { max_blocks: o.max_blocks, ..Limits::default() })?;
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
        Cmd::Generate { prompt, model, max_tokens, o } => {
            let Ok(key) = std::env::var("ANTHROPIC_API_KEY") else {
                bail!("set ANTHROPIC_API_KEY (or use `schemforge serve` as an MCP server, which needs no key)")
            };
            let req = claude::Request { api_key: &key, model: &model, prompt: &prompt, max_blocks: o.max_blocks, max_tokens };
            let mut n = 0usize;
            let text = claude::generate(&req, |t| {
                n += t.matches("\"type\"").count();
                eprint!("\r  planning… {n} ops");
                let _ = std::io::stderr().flush();
            })?;
            eprintln!();
            let plan = Plan::from_text(&text)?;
            std::fs::create_dir_all(&o.out)?;
            std::fs::write(o.out.join(format!("{}.plan.json", builder::slug(&plan.name))), &text)?;
            finish(plan, &o)
        }
        Cmd::Serve => schemforge::mcp::serve(),
        Cmd::Guide => {
            print!("{}", claude::GUIDE);
            Ok(())
        }
    }
}
