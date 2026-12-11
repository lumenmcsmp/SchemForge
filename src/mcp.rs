//! Minimal MCP stdio server (newline-delimited JSON-RPC): lets Claude Code / Desktop build structures
//! with no API key — the host model writes the plan, SchemForge compiles it.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use base64::Engine;
use serde_json::{json, Value};

use crate::builder::{self, Format};
use crate::claude::GUIDE;
use crate::export::DEFAULT_DATA_VERSION;
use crate::plan::Plan;
use crate::world::Limits;

fn tools() -> Value {
    json!([
      {
        "name": "schemforge_guide",
        "description": "Returns the SchemForge build-plan DSL guide (primitives, palette/mix syntax, craft rules, example). Call this once before your first build_structure.",
        "inputSchema": {"type": "object", "properties": {}}
      },
      {
        "name": "build_structure",
        "description": "Compile a JSON build plan (primitives like box/walls/gable_roof/cylinder + palette + mix() texturing; see schemforge_guide) into .schem + .litematic files plus an isometric PNG preview. Returns stats, material list, validation warnings (floating blocks, unsupported lanterns/doors) and the preview image so you can inspect and iterate.",
        "inputSchema": {
          "type": "object",
          "properties": {
            "plan": {"description": "The build plan object (or its JSON string).", "type": ["object", "string"]},
            "output_dir": {"type": "string", "description": "Base directory; each build gets its own timestamped subfolder. Defaults to $SCHEMFORGE_OUT or ~/schematics."},
            "format": {"type": "string", "enum": ["schem", "litematic", "both"], "default": "both"},
            "max_blocks": {"type": "integer", "default": 500000}
          },
          "required": ["plan"]
        }
      }
    ])
}

fn default_dir() -> PathBuf {
    std::env::var_os("SCHEMFORGE_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("schematics"))
}

fn text(t: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": t.into()}]})
}

fn err(t: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": t.into()}], "isError": true})
}

fn build_structure(args: &Value) -> Value {
    let plan = match &args["plan"] {
        Value::String(s) => Plan::from_text(s),
        Value::Null => return err("missing `plan`"),
        v => serde_json::from_value::<Plan>(v.clone()).map_err(Into::into),
    };
    let plan = match plan {
        Ok(p) => p,
        Err(e) => return err(format!("invalid plan: {e}")),
    };
    let format = match args["format"].as_str() {
        Some("schem") => Format::Schem,
        Some("litematic") => Format::Litematic,
        _ => Format::Both,
    };
    let limits = Limits { max_blocks: args["max_blocks"].as_u64().unwrap_or(500_000) as usize, ..Limits::default() };
    let dir = args["output_dir"].as_str().map(PathBuf::from).unwrap_or_else(default_dir);
    let built = match builder::build(plan, limits) {
        Ok(b) => b,
        Err(e) => return err(e.to_string()),
    };
    let (saved, files) = match crate::store::save(&dir, &built, None, crate::store::Meta::for_build(&built), format, DEFAULT_DATA_VERSION) {
        Ok(f) => f,
        Err(e) => return err(format!("write failed: {e:#}")),
    };
    let mut msg = builder::summary(&built);
    msg += &format!("Saved in a new folder (builds never overwrite each other): {}\nFiles:\n", saved.display());
    for f in &files {
        msg += &format!("  {}\n", f.display());
    }
    let mut content = vec![json!({"type": "text", "text": msg})];
    if let Some(png) = files.iter().find(|f| f.extension().is_some_and(|e| e == "png")) {
        if let Ok(bytes) = std::fs::read(png) {
            content.push(json!({"type": "image", "mimeType": "image/png",
                "data": base64::engine::general_purpose::STANDARD.encode(bytes)}));
        }
    }
    json!({"content": content})
}

fn handle(method: &str, params: &Value) -> Option<Result<Value, (i64, String)>> {
    Some(Ok(match method {
        "initialize" => json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "schemforge", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Design builds as JSON plans of primitives (call schemforge_guide first), then call build_structure; inspect the preview image and warnings and iterate."
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => match params["name"].as_str() {
            Some("schemforge_guide") => text(GUIDE),
            Some("build_structure") => build_structure(&params["arguments"]),
            other => return Some(Err((-32602, format!("unknown tool {other:?}")))),
        },
        m if m.starts_with("notifications/") => return None,
        m => return Some(Err((-32601, format!("method not found: {m}")))),
    }))
}

pub fn serve() -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(method) = msg["method"].as_str() else { continue };
        let id = msg.get("id").cloned();
        let result = handle(method, &msg["params"]);
        if let (Some(id), Some(res)) = (id, result) {
            let reply = match res {
                Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
                Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
            };
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
    Ok(())
}
