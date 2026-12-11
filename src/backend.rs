//! Where plans come from: the Anthropic API, or the local `claude` CLI (your Claude Code login/session —
//! no API key needed, and it can attach to an existing session's context).

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::claude::{Client, GUIDE};
use crate::repair::Messages;

#[derive(Clone, Debug)]
pub enum Attach {
    /// Fresh, stateless, tool-less `claude -p` call per round.
    No,
    /// Continue the most recent session of the current directory (forked, so the original is untouched).
    Latest,
    /// Continue a specific session id (forked).
    Session(String),
}

pub enum Backend {
    Api(Client),
    ClaudeCode { model: Option<String>, attach: Attach, session: Option<String> },
}

impl Backend {
    pub fn describe(&self) -> String {
        match self {
            Backend::Api(c) => format!("Anthropic API ({})", c.model),
            Backend::ClaudeCode { attach: Attach::No, .. } => "Claude Code login (fresh context)".into(),
            Backend::ClaudeCode { attach: Attach::Latest, .. } => "Claude Code — attached to latest session in this dir".into(),
            Backend::ClaudeCode { attach: Attach::Session(id), .. } => format!("Claude Code — attached to session {id}"),
        }
    }

    pub fn ask(&mut self, msgs: &Messages, mut progress: impl FnMut(&str)) -> Result<String> {
        match self {
            Backend::Api(c) => c.complete(msgs, |t| progress(t)),
            Backend::ClaudeCode { model, attach, session } => claude_code(model.as_deref(), attach, session, msgs),
        }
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

fn claude_code(model: Option<&str>, attach: &Attach, session: &mut Option<String>, msgs: &Messages) -> Result<String> {
    let mut cmd = Command::new("claude");
    cmd.args(["-p", "--output-format", "json", "--tools", ""]);
    if let Some(m) = model {
        cmd.args(["--model", m]);
    }
    let prompt = match (attach, session.as_deref()) {
        // Later rounds of an attached run: continue the forked session with just the newest message.
        (Attach::No, _) => {
            cmd.args(["--no-session-persistence", "--strict-mcp-config", "--setting-sources", "", "--system-prompt", GUIDE]);
            transcript(msgs)
        }
        (_, Some(id)) => {
            cmd.args(["--resume", id]);
            msgs.last().map(|m| m.1.clone()).unwrap_or_default()
        }
        (Attach::Latest, None) => {
            cmd.args(["--continue", "--fork-session", "--append-system-prompt", GUIDE]);
            msgs[0].1.clone()
        }
        (Attach::Session(id), None) => {
            cmd.args(["--resume", id, "--fork-session", "--append-system-prompt", GUIDE]);
            msgs[0].1.clone()
        }
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting `claude` (is Claude Code installed and on PATH?)")?;
    child.stdin.take().unwrap().write_all(prompt.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("claude exited with {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
    }
    let (text, sid) = parse_output(&String::from_utf8_lossy(&out.stdout))?;
    if !matches!(attach, Attach::No) {
        *session = sid.or(session.take());
    }
    Ok(text)
}

/// Extracts `(result text, session_id)` from `claude -p --output-format json`.
pub fn parse_output(raw: &str) -> Result<(String, Option<String>)> {
    let v: Value = serde_json::from_str(raw.trim()).context("parsing claude output")?;
    if v["is_error"].as_bool().unwrap_or(false) {
        bail!("claude reported an error: {}", v["result"].as_str().unwrap_or("unknown"));
    }
    let text = v["result"].as_str().context("claude output had no `result`")?.to_string();
    Ok((text, v["session_id"].as_str().map(String::from)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_json() {
        let (t, s) = parse_output(r#"{"type":"result","is_error":false,"result":"{\"a\":1}","session_id":"abc"}"#).unwrap();
        assert_eq!((t.as_str(), s.as_deref()), ("{\"a\":1}", Some("abc")));
        assert!(parse_output(r#"{"is_error":true,"result":"nope"}"#).is_err());
    }
}
