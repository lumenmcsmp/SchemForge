//! Local 3D viewer: a tiny HTTP server (std only) + a self-contained WebGL page. The page polls for new
//! models, so the demo can push every build to an open browser tab.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use anyhow::{Context, Result};
use serde_json::{json, Value};

use crate::block::{base_id, split};
use crate::preview::color;
use crate::world::Grid;

const PAGE: &str = include_str!("viewer.html");

/// How the page draws a block (no textures, so shapes are approximated by boxes).
fn shape(base: &str) -> &'static str {
    let n = base.strip_prefix("minecraft:").unwrap_or(base);
    if n.contains("glass") || n == "water" || n.contains("ice") {
        "glass"
    } else if n.ends_with("_slab") {
        "slab"
    } else if n.ends_with("_stairs") {
        "stairs"
    } else if (n.ends_with("fence") || n.ends_with("_wall") && !n.contains("wall_")) || n == "chain" || n.contains("lantern")
        || n.ends_with("torch") && !n.contains("wall_") || n == "iron_bars" || n == "end_rod"
    {
        "pole"
    } else if n.ends_with("_carpet") || n.ends_with("trapdoor") || n.ends_with("pressure_plate") {
        "plate"
    } else if ["poppy", "dandelion", "cornflower", "tulip", "orchid", "allium", "azure", "daisy", "rose", "peony", "lilac", "bush",
        "fern", "grass", "vine", "sapling", "mushroom", "flower"]
        .iter()
        .any(|k| n.contains(k))
        && !n.contains("grass_block")
    {
        "plant"
    } else {
        "full"
    }
}

/// Serialises a grid for the page: palette (colour, shape, state) and a flat `[x,y,z,id,...]` block list.
pub fn model_json(name: &str, g: &Grid) -> String {
    let palette: Vec<Value> = g
        .palette
        .iter()
        .map(|p| {
            let base = base_id(p);
            let props: serde_json::Map<String, Value> = split(p).1.into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
            json!({"n": base, "c": color(base), "s": shape(base), "p": props})
        })
        .collect();
    let mut blocks: Vec<u32> = Vec::with_capacity(g.block_count() * 4);
    let [sx, sy, sz] = g.size;
    for y in 0..sy {
        for z in 0..sz {
            for x in 0..sx {
                let id = g.at(x, y, z);
                if id != 0 {
                    blocks.extend([x as u32, y as u32, z as u32, id]);
                }
            }
        }
    }
    json!({"name": name, "size": g.size, "palette": palette, "blocks": blocks}).to_string()
}

#[derive(Clone)]
pub struct Viewer {
    state: Arc<Mutex<(u64, String)>>,
    pub url: String,
}

impl Viewer {
    /// Starts serving on 127.0.0.1 (preferred port, else any free one).
    pub fn start(port: u16) -> Result<Viewer> {
        let listener = TcpListener::bind(("127.0.0.1", port)).or_else(|_| TcpListener::bind(("127.0.0.1", 0))).context("binding viewer port")?;
        let url = format!("http://127.0.0.1:{}/", listener.local_addr()?.port());
        let state = Arc::new(Mutex::new((0u64, "{}".to_string())));
        let st = state.clone();
        thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let st = st.clone();
                thread::spawn(move || {
                    let _ = handle(conn, &st);
                });
            }
        });
        Ok(Viewer { state, url })
    }

    pub fn set(&self, name: &str, g: &Grid) {
        let json = model_json(name, g);
        let mut s = self.state.lock().unwrap();
        s.0 += 1;
        s.1 = json;
    }

    pub fn open_in_browser(&self) {
        let _ = std::process::Command::new("xdg-open")
            .arg(&self.url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

fn respond(mut c: TcpStream, status: &str, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    write!(c, "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len())?;
    c.write_all(body)
}

fn handle(mut c: TcpStream, st: &Mutex<(u64, String)>) -> std::io::Result<()> {
    // Read the whole request head first; closing with unread bytes would reset the connection.
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 16 * 1024 {
        let n = c.read(&mut buf)?;
        if n == 0 {
            break;
        }
        head.extend_from_slice(&buf[..n]);
    }
    let req = String::from_utf8_lossy(&head);
    let path = req.split_whitespace().nth(1).unwrap_or("/");
    match path.split('?').next().unwrap_or("/") {
        // Inline the current model so the first frame doesn't wait for the poll round-trip.
        "/" => {
            let (v, json) = st.lock().unwrap().clone();
            let page = if v > 0 { PAGE.replacen("/*MODEL*/null", &json.replace("</", "<\\/"), 1) } else { PAGE.to_string() };
            respond(c, "200 OK", "text/html; charset=utf-8", page.as_bytes())
        }
        "/version" => respond(c, "200 OK", "text/plain", st.lock().unwrap().0.to_string().as_bytes()),
        "/model.json" => {
            let body = st.lock().unwrap().1.clone();
            respond(c, "200 OK", "application/json", body.as_bytes())
        }
        _ => respond(c, "404 Not Found", "text/plain", b"not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Plan;
    use crate::world::{Limits, World};

    #[test]
    fn serves_page_and_model() {
        let g = World::compile(
            &Plan::from_text(r#"{"ops":[{"type":"box","block":"oak_slab[type=top]","x1":0,"y1":0,"z1":0,"x2":1,"y2":0,"z2":1}]}"#).unwrap(),
            Limits::default(),
        )
        .into_grid().unwrap();
        let v = Viewer::start(0).unwrap();
        v.set("t", &g);
        let get = |p: &str| {
            let mut s = TcpStream::connect(v.url.trim_start_matches("http://").trim_end_matches('/')).unwrap();
            write!(s, "GET {p} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        assert!(get("/").contains("<canvas"));
        assert_eq!(get("/version").lines().last().unwrap(), "1");
        let m = get("/model.json");
        assert!(m.contains("\"s\":\"slab\"") && m.contains("\"type\":\"top\""));
    }

    #[test]
    fn shapes() {
        assert_eq!(shape("minecraft:oak_stairs"), "stairs");
        assert_eq!(shape("minecraft:spruce_fence"), "pole");
        assert_eq!(shape("minecraft:grass_block"), "full");
        assert_eq!(shape("minecraft:glass_pane"), "glass");
    }
}
