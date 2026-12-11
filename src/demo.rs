//! Interactive demo REPL: type a prompt, get a build, see it rendered in the terminal and (optionally) in
//! a live 3D browser viewer. `/stop` or Ctrl+C kills the model mid-generation.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::backend::Backend;
use crate::builder::{self, Built, Format};
use crate::cancel;
use crate::catalog::BlockSet;
use crate::image_ref;
use crate::store;
use crate::export::DEFAULT_DATA_VERSION;
use crate::terrain::{Scan, Terrain};
use crate::viewer::Viewer;
use crate::world::Limits;

pub struct Demo {
    pub backend: Backend,
    pub terrain: Terrain,
    pub out: PathBuf,
    pub rounds: usize,
    pub visual_rounds: usize,
    pub max_blocks: usize,
    pub seed: u32,
    pub view_port: u16,
    pub open_view: bool,
    /// Explicit block-set spec (`/blocks …` or `--blocks`); otherwise one is detected in the prompt.
    pub blocks_spec: Option<String>,
}

const HELP: &str = "\
  <text>              build it (Claude designs → compile → validate → repair → export)
  /stop               (while building) kill the model right now — Ctrl+C does the same
  /view               open the live 3D viewer in your browser (updates after every build)
  /mode flat          flat ground
  /mode terrain       rolling hills + river (simulated scan; real scanning comes later)
  /seed <n>           re-roll the simulated terrain
  /map                show the terrain map the model sees
  /rounds <n>         repair rounds (0 = off)
  /visual <n>         visual compare-to-reference rounds (needs /image; 0 = off)
  /list               your saved builds (newest first) in the output folder
  /image <path>       attach a reference image to future builds (/image clear, /image to list)
  /blocks <spec>      fix the block set, e.g. /blocks deepslate, waxed copper  (/blocks auto = detect from prompt)
  /usage              tokens (and cost, when known) used this session
  /last               re-show the last build (materials + preview)
  /quit               leave  (also: quit, exit, /q, Ctrl+D; Ctrl+C at the prompt)";

fn cols() -> u32 {
    std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(100u32).clamp(40, 120)
}

fn is_stop(l: &str) -> bool {
    matches!(l.trim().to_ascii_lowercase().as_str(), "/stop" | "stop" | "/cancel" | "cancel")
}

fn is_quit(l: &str) -> bool {
    matches!(l.trim().to_ascii_lowercase().as_str(), "/quit" | "/exit" | "/q" | "quit" | "exit" | ":q")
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
        println!("SchemForge demo  —  mode: {}  |  backend: {}  |  builds → {}/<timestamp>_<name>/", self.terrain.label(), self.backend.describe(), self.out.display());
        println!("Describe a build.  /help for commands, /stop or Ctrl+C cancels the model, /quit leaves.");
    }

    fn build(&mut self, prompt: &str, viewer: &Option<Viewer>) -> Result<Built> {
        let t0 = Instant::now();
        let before = self.backend.usage;
        let limits = Limits { max_blocks: self.max_blocks, ..Limits::default() };
        let blocks = match &self.blocks_spec {
            Some(spec) => Some(BlockSet::from_spec(spec)).filter(|b| !b.ids.is_empty()),
            None => BlockSet::from_prompt(prompt),
        };
        if let Some(b) = &blocks {
            println!("  block set: {}", b.summary());
        }
        if !self.backend.images.is_empty() {
            println!("  reference: {}", self.backend.images.iter().map(|i| i.path.display().to_string()).collect::<Vec<_>>().join(", "));
        }
        let context = crate::brief::context(&self.terrain, blocks.as_ref(), &self.backend.images);
        let visual = if self.backend.images.is_empty() { 0 } else { self.visual_rounds };
        let ref_hist = self.backend.images.first().and_then(|i| crate::colorstat::reference(&i.path));
        let backend = &mut self.backend;
        let mut ask = |m: &crate::repair::Messages, x: &[crate::image_ref::ImageData]| {
            let start = Instant::now();
            let mut n = 0usize;
            let r = backend.ask(m, x, |t| {
                n += t.matches("\"type\"").count();
                let ops = if n > 0 { format!(", {n} ops") } else { String::new() };
                eprint!("\r  designing… {}s{ops}  (/stop to cancel)   ", start.elapsed().as_secs());
                let _ = std::io::stderr().flush();
            });
            eprint!("\r{:60}\r", "");
            r
        };
        let result = crate::repair::run(prompt, &context, self.max_blocks, self.rounds, visual, ref_hist.as_deref(), limits, blocks.as_ref(), &mut ask, &mut |l| println!("  {l}"));
        let used = self.backend.usage.since(before);
        let (built, text) = match result {
            Ok(r) => r,
            Err(e) => {
                if !used.is_empty() {
                    println!("  usage before stop: {used}");
                }
                return Err(e);
            }
        };
        let mut meta = store::Meta::for_build(&built);
        meta.prompt = Some(prompt.to_string());
        meta.terrain = self.terrain.label().to_string();
        meta.backend = self.backend.describe();
        meta.tokens = used;
        meta.seconds = t0.elapsed().as_secs_f64();
        let (dir, files) = store::save(&self.out, &built, Some(&text), meta, Format::Both, DEFAULT_DATA_VERSION)?;
        show(&built, &files);
        println!("  saved in {}", dir.display());
        if let Some(v) = viewer {
            v.set(&built.plan.name, &built.grid);
        }
        println!("  tokens: {used}");
        println!("  done in {:?}", t0.elapsed());
        Ok(built)
    }

    fn start_viewer(&self, viewer: &mut Option<Viewer>, last: &Option<Built>) {
        if viewer.is_none() {
            match Viewer::start(self.view_port) {
                Ok(v) => {
                    if let Some(b) = last {
                        v.set(&b.plan.name, &b.grid);
                    }
                    *viewer = Some(v);
                }
                Err(e) => return println!("viewer failed to start: {e:#}"),
            }
        }
        let v = viewer.as_ref().unwrap();
        println!("viewer: {}  (updates after every build)", v.url);
        v.open_in_browser();
    }

    pub fn run(mut self) -> Result<()> {
        self.banner();
        let busy = Arc::new(AtomicBool::new(false));

        // Ctrl+C: cancel the running model, or quit when idle.
        let b = busy.clone();
        let _ = ctrlc::set_handler(move || {
            if b.load(Ordering::SeqCst) {
                cancel::request();
            } else {
                println!();
                std::process::exit(0);
            }
        });

        // stdin reader: while a build runs, `/stop` cancels immediately; everything else queues for later.
        let (tx, rx) = mpsc::channel::<String>();
        let b = busy.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if b.load(Ordering::SeqCst) && is_stop(&line) {
                    cancel::request();
                } else if tx.send(line).is_err() {
                    break;
                }
            }
        });

        let mut viewer: Option<Viewer> = None;
        let mut last: Option<Built> = None;
        if self.open_view {
            self.start_viewer(&mut viewer, &last);
        }
        'repl: loop {
            print!("\n[{}] > ", self.terrain.label());
            std::io::stdout().flush()?;
            let line = loop {
                match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(l) => break l,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break 'repl,
                }
            };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if is_quit(line) {
                break;
            }
            if is_stop(line) {
                println!("nothing is running");
                continue;
            }
            let (cmd, arg) = line.split_once(' ').map_or((line, ""), |(c, a)| (c, a.trim()));
            match cmd {
                "/help" | "/?" => println!("{HELP}"),
                "/view" => self.start_viewer(&mut viewer, &last),
                "/image" | "/images" => match arg {
                    "" => {
                        if self.backend.images.is_empty() {
                            println!("no reference image; usage: /image <path>  (drag a file into the terminal)");
                        }
                        for i in &self.backend.images {
                            println!("  {} ({}x{})", i.path.display(), i.width, i.height);
                        }
                    }
                    "clear" | "none" | "off" => {
                        self.backend.images.clear();
                        println!("reference images cleared");
                    }
                    path => match image_ref::load(&image_ref::clean_path(path)) {
                        Ok(img) => {
                            println!("attached {} ({}x{} → sent as {})", img.path.display(), img.width, img.height, img.media_type);
                            self.backend.images.push(img);
                        }
                        Err(e) => println!("  {e:#}"),
                    },
                },
                "/blocks" => match arg {
                    "" => match &self.blocks_spec {
                        Some(s) => println!("block set fixed to: {}", BlockSet::from_spec(s).summary()),
                        None => println!("auto: detected from the prompt (\"using … deepslate and waxed copper\"); or /blocks <spec>"),
                    },
                    "auto" | "clear" | "off" => {
                        self.blocks_spec = None;
                        println!("block set: auto-detect from the prompt");
                    }
                    spec => {
                        let b = BlockSet::from_spec(spec);
                        println!("block set: {}", b.summary());
                        self.blocks_spec = (!b.ids.is_empty()).then(|| spec.to_string());
                    }
                },
                "/list" => {
                    let all = store::list(&self.out);
                    if all.is_empty() {
                        println!("no builds in {} yet", self.out.display());
                    }
                    for (d, m) in all.iter().take(15) {
                        println!("{}", store::describe(d, m));
                    }
                }
                "/usage" => println!("session: {}", self.backend.usage),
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
                "/visual" => match arg.parse() {
                    Ok(n) => self.visual_rounds = n,
                    Err(_) => println!("usage: /visual <n>"),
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
                _ => {
                    cancel::reset();
                    busy.store(true, Ordering::SeqCst);
                    let r = self.build(line, &viewer);
                    busy.store(false, Ordering::SeqCst);
                    match r {
                        Ok(b) => last = Some(b),
                        Err(e) if cancel::is_cancel(&e) => println!("  stopped — the model was killed, nothing was built."),
                        Err(e) => println!("  failed: {e:#}"),
                    }
                    cancel::reset();
                }
            }
        }
        if !self.backend.usage.is_empty() {
            println!("session usage: {}", self.backend.usage);
        }
        Ok(())
    }
}

