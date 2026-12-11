//! Where plans come from: the Anthropic API, or the local `claude` CLI (your Claude Code login/session —
//! no API key needed, and it can attach to an existing session's context). Both are cancellable and
//! report token usage.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::cancel::{self, Cancelled};
use crate::claude::{Client, GUIDE};
use crate::image_ref::ImageData;
use crate::repair::Messages;
use crate::usage::Usage;

#[derive(Clone, Debug)]
pub enum Attach {
    /// Fresh, stateless, tool-less `claude -p` call per round.
    No,
    /// Continue the most recent session of the current directory (forked, so the original is untouched).
    Latest,
    /// Continue a specific session id (forked).
    Session(String),
}

pub enum Kind {
    Api(Client),
    ClaudeCode { model: Option<String>, attach: Attach, session: Option<String> },
}

pub struct Backend {
    pub kind: Kind,
    /// Reference images attached to the first message of every build.
    pub images: Vec<ImageData>,
    /// Cumulative usage of every completed request made through this backend.
    pub usage: Usage,
}

impl Backend {
    pub fn new(kind: Kind) -> Backend {
        Backend { kind, images: Vec::new(), usage: Usage::default() }
    }

    pub fn describe(&self) -> String {
        match &self.kind {
            Kind::Api(c) => format!("Anthropic API ({})", c.model),
            Kind::ClaudeCode { attach: Attach::No, .. } => "Claude Code login (fresh context)".into(),
            Kind::ClaudeCode { attach: Attach::Latest, .. } => "Claude Code — attached to latest session in this dir".into(),
            Kind::ClaudeCode { attach: Attach::Session(id), .. } => format!("Claude Code — attached to session {id}"),
        }
    }

    /// Sends the conversation. `progress` is called with streamed text (possibly empty) several times a second,
    /// so callers can render a live timer. Returns `Err(Cancelled)` if [`cancel::request`] fires.
    pub fn ask(&mut self, msgs: &Messages, extra: &[ImageData], mut progress: impl FnMut(&str)) -> Result<String> {
        let (text, usage) = match &mut self.kind {
            Kind::Api(c) => c.complete(msgs, &self.images, extra, |t| progress(t))?,
            Kind::ClaudeCode { model, attach, session } => claude_code(model.as_deref(), attach, session, msgs, &self.images, extra, &mut progress)?,
        };
        self.usage.add(usage);
        Ok(text)
    }
}

fn transcript(msgs: &Messages) -> String {
    if msgs.len() == 1 {
        return msgs[0].1.clone();
    }
    let mut s = String::new();
    for (role, text) in msgs {
        s += &format!("[{role}]\n{text}\n\n");
    }
    s + "Reply as the assistant with the complete corrected JSON plan only."
}

fn claude_code(
    model: Option<&str>,
    attach: &Attach,
    session: &mut Option<String>,
    msgs: &Messages,
    images: &[ImageData],
    extra: &[ImageData],
    progress: &mut dyn FnMut(&str),
) -> Result<(String, Usage)> {
    let mut cmd = Command::new("claude");
    // stream-json in/out so images can be sent as content blocks; the final `result` line has text + usage.
    cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--tools", ""]);
    if let Some(m) = model {
        cmd.args(["--model", m]);
    }
    // Images ride along only when the model sees the first message: fresh runs, or the first call of an attached run.
    let mut send_images = false;
    let prompt = match (attach, session.as_deref()) {
        (Attach::No, _) => {
            cmd.args(["--no-session-persistence", "--strict-mcp-config", "--setting-sources", "", "--system-prompt", GUIDE]);
            send_images = true;
            transcript(msgs)
        }
        // Later rounds of an attached run: continue the forked session with just the newest message.
        (_, Some(id)) => {
            cmd.args(["--resume", id]);
            msgs.last().map(|m| m.1.clone()).unwrap_or_default()
        }
        (Attach::Latest, None) => {
            cmd.args(["--continue", "--fork-session", "--append-system-prompt", GUIDE]);
            send_images = true;
            msgs[0].1.clone()
        }
        (Attach::Session(id), None) => {
            cmd.args(["--resume", id, "--fork-session", "--append-system-prompt", GUIDE]);
            send_images = true;
            msgs[0].1.clone()
        }
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting `claude` (is Claude Code installed and on PATH?)")?;
    let mut content = if send_images { crate::image_ref::content_blocks(images) } else { Vec::new() };
    content.extend(crate::image_ref::content_blocks(extra));
    content.push(serde_json::json!({"type": "text", "text": prompt}));
    let line = serde_json::json!({"type": "user", "message": {"role": "user", "content": content}}).to_string() + "\n";
    let mut stdin = child.stdin.take().unwrap();
    thread::spawn(move || {
        let _ = stdin.write_all(line.as_bytes());
    });
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let out_t = thread::spawn(move || {
        let mut v = Vec::new();
        let _ = so.read_to_end(&mut v);
        v
    });
    let err_t = thread::spawn(move || {
        let mut v = Vec::new();
        let _ = se.read_to_end(&mut v);
        v
    });
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if cancel::is_cancelled() {
            // Killing the process stops the model's work (the request is dropped with it).
            let _ = child.kill();
            let _ = child.wait();
            return Err(Cancelled.into());
        }
        progress("");
        thread::sleep(Duration::from_millis(200));
    };
    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();
    if !status.success() {
        bail!("claude exited with {status}: {}", String::from_utf8_lossy(&stderr).trim());
    }
    let (text, sid, usage) = parse_output(&String::from_utf8_lossy(&stdout))?;
    if !matches!(attach, Attach::No) {
        *session = sid.or(session.take());
    }
    Ok((text, usage))
}

/// Extracts `(result text, session_id, usage)` from `claude -p --output-format json`.
pub fn parse_output(raw: &str) -> Result<(String, Option<String>, Usage)> {
    // stream-json: one object per line, the last `result` line is the answer; plain json: a single object.
    let v: Value = raw
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .find(|v| v["type"] == "result")
        .map(Ok)
        .unwrap_or_else(|| serde_json::from_str(raw.trim()))
        .context("parsing claude output")?;
    if v["is_error"].as_bool().unwrap_or(false) {
        bail!("claude reported an error: {}", v["result"].as_str().unwrap_or("unknown"));
    }
    let text = v["result"].as_str().context("claude output had no `result`")?.to_string();
    let mut usage = Usage::from_json(&v["usage"]);
    usage.cost_usd = v["total_cost_usd"].as_f64().unwrap_or(0.0);
    Ok((text, v["session_id"].as_str().map(String::from), usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_json_with_usage() {
        let (t, s, u) = parse_output(
            r#"{"type":"result","is_error":false,"result":"{\"a\":1}","session_id":"abc","total_cost_usd":0.02,
                "usage":{"input_tokens":5,"output_tokens":700,"cache_read_input_tokens":100,"cache_creation_input_tokens":0}}"#,
        )
        .unwrap();
        assert_eq!((t.as_str(), s.as_deref()), ("{\"a\":1}", Some("abc")));
        assert_eq!((u.output, u.cache_read, u.cost_usd), (700, 100, 0.02));
        assert!(parse_output(r#"{"is_error":true,"result":"nope"}"#).is_err());
    }
}
