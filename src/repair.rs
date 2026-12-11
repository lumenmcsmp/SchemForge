//! Generate → compile → validate → feed warnings back to the model, keeping the best result.

use anyhow::Result;

use crate::builder::{self, Built};
use crate::plan::Plan;
use crate::world::Limits;

pub type Messages = Vec<(&'static str, String)>;

/// Lower is better. Floating blocks count 1 each, other warnings 25, truncation 10_000.
pub fn score(b: &Built) -> usize {
    let other = b.report.warnings.iter().filter(|w| !w.starts_with("  ")).count();
    b.report.floating_blocks + other.saturating_sub((b.report.floating_blocks > 0) as usize) * 25
        + if b.truncated { 10_000 } else { 0 }
}

pub fn issues(b: &Built) -> Vec<String> {
    let mut v = b.report.warnings.clone();
    if b.truncated {
        v.push("the block budget was exceeded and the build was truncated: simplify or shrink it".into());
    }
    v
}

fn feedback(b: &Built) -> String {
    format!(
        "The compiler built your plan ({}x{}x{}, {} blocks) but reported problems:\n{}\n\nFix them and reply with the COMPLETE corrected JSON plan only. Keep everything that was fine.",
        b.grid.size[0], b.grid.size[1], b.grid.size[2], b.grid.block_count(), issues(b).join("\n")
    )
}

/// Runs up to `rounds` repair passes. `ask` sends the conversation and returns the model's reply text.
/// Returns the best build and its raw plan text.
pub fn run(
    prompt: &str,
    context: &str,
    max_blocks: usize,
    rounds: usize,
    limits: Limits,
    allowed: Option<&crate::catalog::BlockSet>,
    ask: &mut dyn FnMut(&Messages) -> Result<String>,
    log: &mut dyn FnMut(&str),
) -> Result<(Built, String)> {
    let mut msgs: Messages = vec![(
        "user",
        format!("Build request: {prompt}\n{context}\nBlock budget: at most {max_blocks} blocks. Reply with the JSON plan only."),
    )];
    let mut text = ask(&msgs)?; // a cancel here propagates: nothing to keep yet
    let mut best = builder::build_with(Plan::from_text(&text)?, limits, allowed)?;
    let mut best_text = text.clone();
    for round in 1..=rounds {
        if issues(&best).is_empty() {
            break;
        }
        log(&format!("repair round {round}/{rounds}: {} issue(s), score {}", issues(&best).len(), score(&best)));
        let fb = feedback(&best);
        msgs.push(("assistant", text.clone()));
        msgs.push(("user", fb));
        text = match ask(&msgs) {
            Ok(t) => t,
            Err(e) if crate::cancel::is_cancel(&e) => {
                log("stopped; keeping the best build so far");
                break;
            }
            Err(e) => return Err(e),
        };
        // A malformed or empty repair must never replace a working build.
        match Plan::from_text(&text).and_then(|p| builder::build_with(p, limits, allowed)) {
            Ok(b) if score(&b) < score(&best) => {
                best = b;
                best_text = text.clone();
            }
            Ok(_) => log("  repair did not improve the build; keeping the previous one"),
            Err(e) => log(&format!("  repair unusable ({e}); keeping the previous build")),
        }
        // Keep iterating from the best known plan, not a worse one.
        text = best_text.clone();
    }
    Ok((best, best_text))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAD: &str = r#"{"name":"t","ops":[{"type":"box","block":"stone","x1":0,"y1":0,"z1":0,"x2":2,"y2":0,"z2":2},
        {"type":"set","block":"stone","x":1,"y":5,"z":1}]}"#;
    const GOOD: &str = r#"{"name":"t","ops":[{"type":"box","block":"stone","x1":0,"y1":0,"z1":0,"x2":2,"y2":0,"z2":2},
        {"type":"line","block":"stone","x1":1,"y1":0,"z1":1,"x2":1,"y2":5,"z2":1}]}"#;

    #[test]
    fn repairs_floating_block_and_sends_coordinates() {
        let mut calls = 0;
        let mut seen_feedback = String::new();
        let mut ask = |m: &Messages| -> Result<String> {
            calls += 1;
            if calls == 2 {
                seen_feedback = m.last().unwrap().1.clone();
            }
            Ok(if calls == 1 { BAD } else { GOOD }.to_string())
        };
        let (b, text) = run("x", "", 1000, 2, Limits::default(), None, &mut ask, &mut |_| {}).unwrap();
        assert_eq!(calls, 2, "stops once clean");
        assert!(issues(&b).is_empty());
        assert!(text.contains("line"));
        assert!(seen_feedback.contains("floating cluster") && seen_feedback.contains("y 5..5"));
    }

    #[test]
    fn bad_repair_never_replaces_good_build() {
        let mut calls = 0;
        let mut ask = |_: &Messages| -> Result<String> {
            calls += 1;
            Ok(if calls == 1 { BAD.to_string() } else { "not json".to_string() })
        };
        let (b, _) = run("x", "", 1000, 2, Limits::default(), None, &mut ask, &mut |_| {}).unwrap();
        assert_eq!(b.report.floating_blocks, 1);
        assert_eq!(calls, 3);
    }
}
