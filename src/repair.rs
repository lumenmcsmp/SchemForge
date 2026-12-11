//! Generate → compile → validate → feed warnings back to the model, keeping the best result.

use anyhow::Result;

use crate::builder::{self, Built};
use crate::plan::Plan;
use crate::world::Limits;

pub type Messages = Vec<(&'static str, String)>;

/// Sends the conversation plus extra images attached to the newest message; returns the model's reply text.
pub type Ask<'a> = dyn FnMut(&Messages, &[crate::image_ref::ImageData]) -> Result<String> + 'a;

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
    visual_rounds: usize,
    ref_hist: Option<&[f32]>,
    limits: Limits,
    allowed: Option<&crate::catalog::BlockSet>,
    ask: &mut Ask,
    log: &mut dyn FnMut(&str),
) -> Result<(Built, String)> {
    let mut msgs: Messages = vec![(
        "user",
        format!("Build request: {prompt}\n{context}\nBlock budget: at most {max_blocks} blocks. Reply with the JSON plan only."),
    )];
    let mut text = ask(&msgs, &[])?; // a cancel here propagates: nothing to keep yet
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
        text = match ask(&msgs, &[]) {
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
    // Visual rounds: show the model its own render next to the reference and let it fix the differences.
    for round in 1..=visual_rounds {
        let (png, (w, h), stats) = match crate::preview::render_png_stats(&best.grid, 900) {
            Ok(r) => r,
            Err(_) => break,
        };
        log(&format!("visual round {round}/{visual_rounds}: comparing the build with the reference"));
        let shot = crate::image_ref::from_png(&png, "build-preview.png", w, h);
        msgs.push(("assistant", best_text.clone()));
        let colours = ref_hist.map(|r| crate::colorstat::compare(r, &stats)).unwrap_or_default();
        msgs.push(("user", format!("{VISUAL_FEEDBACK}\n\n{colours}")));
        let reply = match ask(&msgs, &[shot]) {
            Ok(t) => t,
            Err(e) if crate::cancel::is_cancel(&e) => {
                log("stopped; keeping the best build so far");
                break;
            }
            Err(e) => return Err(e),
        };
        msgs.truncate(msgs.len() - 2);
        match Plan::from_text(&reply).and_then(|p| builder::build_with(p, limits, allowed)) {
            // Visual edits may cost a few warnings, but never a truncated build or a big structural regression.
            Ok(b) if !b.truncated && score(&b) <= score(&best) + 60 => {
                log(&format!("  accepted: score {} -> {}", score(&best), score(&b)));
                best = b;
                best_text = reply;
            }
            Ok(_) => log("  visual revision was worse structurally; keeping the previous build"),
            Err(e) => log(&format!("  visual revision unusable ({e}); keeping the previous build")),
        }
    }
    Ok((best, best_text))
}

const VISUAL_FEEDBACK: &str = "The newest attached image is an isometric render of the build your plan produced (a crude software render: \
colours are approximate and flat-shaded, so judge SHAPE, proportions, silhouette, layout, counts and heights, not shading). \
Compare it carefully with the reference image from the original request. Identify the biggest differences, for example: \
elements too small/large/few/many, wrong heights, wrong positions, smooth where the reference is jagged, wrong ground footprint, \
missing features. Then reply with the COMPLETE improved JSON plan only (no prose), changing what brings it closer to the reference \
and keeping what already matches. Stay inside the block set and block budget.";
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
        let mut ask = |m: &Messages, _: &[crate::image_ref::ImageData]| -> Result<String> {
            calls += 1;
            if calls == 2 {
                seen_feedback = m.last().unwrap().1.clone();
            }
            Ok(if calls == 1 { BAD } else { GOOD }.to_string())
        };
        let (b, text) = run("x", "", 1000, 2, 0, None, Limits::default(), None, &mut ask, &mut |_| {}).unwrap();
        assert_eq!(calls, 2, "stops once clean");
        assert!(issues(&b).is_empty());
        assert!(text.contains("line"));
        assert!(seen_feedback.contains("floating cluster") && seen_feedback.contains("y 5..5"));
    }

    #[test]
    fn bad_repair_never_replaces_good_build() {
        let mut calls = 0;
        let mut ask = |_: &Messages, _: &[crate::image_ref::ImageData]| -> Result<String> {
            calls += 1;
            Ok(if calls == 1 { BAD.to_string() } else { "not json".to_string() })
        };
        let (b, _) = run("x", "", 1000, 2, 0, None, Limits::default(), None, &mut ask, &mut |_| {}).unwrap();
        assert_eq!(b.report.floating_blocks, 1);
        assert_eq!(calls, 3);
    }

    #[test]
    fn visual_round_attaches_render_and_accepts_revision() {
        let mut shots = 0;
        let mut ask = |_: &Messages, x: &[crate::image_ref::ImageData]| -> Result<String> {
            shots += x.len();
            Ok(if x.is_empty() { GOOD } else { "{\"name\":\"v\",\"ops\":[{\"type\":\"box\",\"block\":\"stone\",\"x1\":0,\"y1\":0,\"z1\":0,\"x2\":4,\"y2\":2,\"z2\":4}]}" }.to_string())
        };
        let (b, text) = run("x", "", 1000, 1, 1, None, Limits::default(), None, &mut ask, &mut |_| {}).unwrap();
        assert_eq!(shots, 1);
        assert!(text.contains("\"v\"") && b.grid.size[0] == 5);
    }
}
