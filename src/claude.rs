//! Streaming Anthropic Messages API client (blocking, SSE).

use std::io::{BufRead, BufReader};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

pub const GUIDE: &str = include_str!("guide.md");
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";

pub struct Request<'a> {
    pub api_key: &'a str,
    pub model: &'a str,
    pub prompt: &'a str,
    pub max_blocks: usize,
    pub max_tokens: u32,
}

/// Streams a plan from Claude, calling `on_text` with each text delta. Returns the full text.
pub fn generate(req: &Request, mut on_text: impl FnMut(&str)) -> Result<String> {
    let body = json!({
        "model": req.model,
        "max_tokens": req.max_tokens,
        "stream": true,
        // Cache the (large, constant) guide so repeated builds are cheaper and faster.
        "system": [{"type": "text", "text": GUIDE, "cache_control": {"type": "ephemeral"}}],
        "messages": [{
            "role": "user",
            "content": format!("Build request: {}\nBlock budget: at most {} blocks. Reply with the JSON plan only.", req.prompt, req.max_blocks)
        }],
    });
    let resp = ureq::post("https://api.anthropic.com/v1/messages")
        .set("x-api-key", req.api_key)
        .set("anthropic-version", "2023-06-01")
        .set("content-type", "application/json")
        .timeout(std::time::Duration::from_secs(900))
        .send_json(body);
    let resp = match resp {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => bail!("Anthropic API error {code}: {}", r.into_string().unwrap_or_default()),
        Err(e) => return Err(e).context("calling Anthropic API"),
    };
    let mut text = String::new();
    for line in BufReader::new(resp.into_reader()).lines() {
        let line = line?;
        let Some(data) = line.strip_prefix("data: ") else { continue };
        let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
        match v["type"].as_str() {
            Some("content_block_delta") => {
                if let Some(t) = v["delta"]["text"].as_str() {
                    text.push_str(t);
                    on_text(t);
                }
            }
            Some("error") => bail!("stream error: {}", v["error"]),
            _ => {}
        }
    }
    Ok(text)
}
