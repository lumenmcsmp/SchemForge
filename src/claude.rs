//! Streaming Anthropic Messages API client (blocking, SSE).

use std::io::{BufRead, BufReader, ErrorKind};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::cancel::{self, Cancelled};
use crate::usage::Usage;

pub const GUIDE: &str = include_str!("guide.md");
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";

pub struct Client {
    pub api_key: String,
    pub model: String,
    pub max_tokens: u32,
}

impl Client {
    /// Streams a reply, calling `on_text` with each delta (and with "" on idle ticks). Cancellable: dropping the
    /// connection makes the API stop generating. Returns the text and token usage.
    pub fn complete(&self, msgs: &[(&str, String)], images: &[crate::image_ref::ImageData], extra: &[crate::image_ref::ImageData], mut on_text: impl FnMut(&str)) -> Result<(String, Usage)> {
        let last = msgs.len().saturating_sub(1);
        let messages: Vec<Value> = msgs
            .iter()
            .enumerate()
            .map(|(i, (r, c))| {
                let mut imgs: Vec<crate::image_ref::ImageData> = Vec::new();
                if i == 0 {
                    imgs.extend(images.iter().cloned());
                }
                if i == last {
                    imgs.extend(extra.iter().cloned());
                }
                if !imgs.is_empty() {
                    let mut blocks = crate::image_ref::content_blocks(&imgs);
                    blocks.push(json!({"type": "text", "text": c}));
                    json!({"role": r, "content": blocks})
                } else {
                    json!({"role": r, "content": c})
                }
            })
            .collect();
        let body = json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "stream": true,
            // Cache the (large, constant) guide so repeated builds and repair rounds are cheaper and faster.
            "system": [{"type": "text", "text": GUIDE, "cache_control": {"type": "ephemeral"}}],
            "messages": messages,
        });
        // A short socket read timeout lets us poll for cancellation between SSE events.
        let agent = ureq::AgentBuilder::new().timeout_read(Duration::from_secs(2)).build();
        let mut attempts = 0;
        let resp = loop {
            if cancel::is_cancelled() {
                return Err(Cancelled.into());
            }
            attempts += 1;
            let r = agent
                .post("https://api.anthropic.com/v1/messages")
                .set("x-api-key", &self.api_key)
                .set("anthropic-version", "2023-06-01")
                .set("content-type", "application/json")
                .send_json(body.clone());
            match r {
                Ok(r) => break r,
                Err(ureq::Error::Status(code, r)) => bail!("Anthropic API error {code}: {}", r.into_string().unwrap_or_default()),
                Err(ureq::Error::Transport(t)) if attempts < 4 && t.to_string().to_lowercase().contains("timed out") => {
                    on_text("");
                }
                Err(e) => return Err(e).context("calling Anthropic API"),
            }
        };
        let mut reader = BufReader::new(resp.into_reader());
        let (mut text, mut usage) = (String::new(), Usage::default());
        let mut buf: Vec<u8> = Vec::new();
        loop {
            if cancel::is_cancelled() {
                return Err(Cancelled.into()); // `reader` drops here, closing the connection
            }
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                    on_text("");
                    continue;
                }
                Err(e) => return Err(e).context("reading stream"),
            }
            if !buf.ends_with(b"\n") {
                continue; // partial line before EOF/timeout; keep accumulating
            }
            let line = String::from_utf8_lossy(&buf).trim_end().to_string();
            buf.clear();
            let Some(data) = line.strip_prefix("data: ") else { continue };
            let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
            match v["type"].as_str() {
                Some("message_start") => usage = Usage::from_json(&v["message"]["usage"]),
                Some("message_delta") => {
                    if let Some(o) = v["usage"]["output_tokens"].as_u64() {
                        usage.output = o;
                    }
                }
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
        Ok((text, usage))
    }
}
