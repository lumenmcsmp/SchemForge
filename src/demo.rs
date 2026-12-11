//! Interactive demo REPL: type a prompt, get a build, see it rendered in the terminal.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;

use crate::backend::Backend;
use crate::builder::{self, Built, Format};
use crate::export::DEFAULT_DATA_VERSION;
use crate::terrain::{Scan, Terrain};
use crate::world::Limits;

pub struct Demo {
    pub backend: Backend,
    pub terrain: Terrain,
    pub out: PathBuf,
    pub rounds: usize,
    pub max_blocks: usize,
    pub seed: u32,
}

const HELP: &str = "\
  <text>              build it (Claude designs → compile → validate → repair → export)
  /mode flat          flat ground
  /mode terrain       rolling hills + river (simulated scan; real scanning comes later)
  /seed <n>           re-roll the simulated terrain
  /map                show the terrain map the model sees
  /rounds <n>         repair rounds (0 = off)
  /last               re-show the last build (materials + preview)
  /help  /quit";

fn cols() -> u32 {
    std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(100u32).clamp(40, 120)
}

fn show(b: &Built, files: &[PathBuf]) {
    print!("{}", builder::summary(b));
    print!("{}", crate::preview::to_ansi(&crate::preview::render(&b.grid, 6), cols()));
    for f in files {
        println!("  → {}", f.display());
    }
}

impl Demo {
    fn banner(&self) {
        println!("SchemForge demo  —  mode: {}  |  backend: {}  |  out: {}", self.terrain.label(), self.backend.describe(), self.out.display());
        println!("Describe a build, or /help.");
    }

    fn build(&mut self, prompt: &str) -> Result<Built> {
        let t0 = Instant::now();
        let limits = Limits { max_blocks: self.max_blocks, ..Limits::default() };
        let context = self.terrain.describe();
        let backend = &mut self.backend;
        let mut ask = |m: &crate::repair::Messages| {
            let start = Instant::now();
            let mut n = 0usize;
            let r = backend.ask(m, |t| {
                n += t.matches("\"type\"").count();
                eprint!("\r  designing… {n} ops, {}s", start.elapsed().as_secs());
                let _ = std::io::stderr().flush();
            });
            eprintln!("\r  designed in {}s              ", start.elapsed().as_secs());
            r
        };
        let (built, text) =
            crate::repair::run(prompt, &context, self.max_blocks, self.rounds, limits, &mut ask, &mut |l| println!("  {l}"))?;
        let files = builder::write_files(&built, &self.out, Format::Both, DEFAULT_DATA_VERSION)?;
        std::fs::write(self.out.join(format!("{}.plan.json", builder::slug(&built.plan.name))), text)?;
        show(&built, &files);
        println!("  done in {:?}", t0.elapsed());
        Ok(built)
    }

    pub fn run(mut self) -> Result<()> {
        self.banner();
        let mut last: Option<Built> = None;
        let stdin = std::io::stdin();
        loop {
            print!("\n[{}] > ", self.terrain.label());
            std::io::stdout().flush()?;
            let mut line = String::new();
            if stdin.lock().read_line(&mut line)? == 0 {
                break;
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let (cmd, arg) = line.split_once(' ').map_or((line, ""), |(c, a)| (c, a.trim()));
            match cmd {
                "/quit" | "/exit" | "/q" => break,
                "/help" | "/?" => println!("{HELP}"),
                "/mode" => match arg {
                    "flat" => self.terrain = Terrain::Flat,
                    "terrain" => self.terrain = Terrain::Scan(Scan::demo(self.seed)),
                    _ => println!("usage: /mode flat|terrain"),
                },
                "/seed" => match arg.parse() {
                    Ok(n) => {
                        self.seed = n;
                        if matches!(self.terrain, Terrain::Scan(_)) {
                            self.terrain = Terrain::Scan(Scan::demo(n));
                        }
                    }
                    Err(_) => println!("usage: /seed <number>"),
                },
                "/rounds" => match arg.parse() {
                    Ok(n) => self.rounds = n,
                    Err(_) => println!("usage: /rounds <n>"),
                },
                "/map" => match &self.terrain {
                    Terrain::Flat => println!("flat ground, nothing to map"),
                    Terrain::Scan(s) => print!("{}", s.ascii_map()),
                },
                "/last" => match &last {
                    Some(b) => show(b, &[]),
                    None => println!("nothing built yet"),
                },
                c if c.starts_with('/') => println!("unknown command {c}, try /help"),
                _ => match self.build(line) {
                    Ok(b) => last = Some(b),
                    Err(e) => println!("  failed: {e:#}"),
                },
            }
        }
        Ok(())
    }
}
