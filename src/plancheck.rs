//! Plan-level proportion checks: things the block grid can't reveal (an arch is "too small" only relative to its
//! neighbours). Warnings feed the repair loop like any other.

use crate::plan::{Op, Plan};

fn kind(o: &Op) -> String {
    o.kind.to_ascii_lowercase()
}

fn span(o: &Op) -> i32 {
    (o.x2 - o.x1).abs().max((o.z2 - o.z1).abs()) + 1
}

fn rise(o: &Op) -> i32 {
    if o.height > 0 { o.height } else { span(o) / 2 }
}

fn spot(i: usize, o: &Op) -> String {
    format!("op #{i} ({} at x {}..{}, z {}..{})", kind(o), o.x1.min(o.x2), o.x1.max(o.x2), o.z1.min(o.z2), o.z1.max(o.z2))
}

pub fn check(plan: &Plan) -> Vec<String> {
    let mut out = Vec::new();
    let arches: Vec<(usize, &Op)> = plan.ops.iter().enumerate().filter(|(_, o)| kind(o) == "arch").collect();
    let spires: Vec<(usize, &Op)> = plan.ops.iter().enumerate().filter(|(_, o)| kind(o) == "spire").collect();

    // 1. Hairline arches read as noise.
    let thin: Vec<String> = arches.iter().filter(|(_, o)| o.thickness < 2 && span(o) >= 5).map(|(i, o)| spot(*i, o)).collect();
    if !thin.is_empty() {
        out.push(format!("size check: {} arch(es) have thickness < 2 and look like thin wires: {} — use thickness 2-3 and width 2-3", thin.len(), thin.iter().take(4).cloned().collect::<Vec<_>>().join("; ")));
    }

    // 2. Arches vs the spires they stand among.
    if spires.len() >= 2 && !arches.is_empty() {
        let mut hs: Vec<i32> = spires.iter().map(|(_, o)| o.height).collect();
        hs.sort_unstable();
        let median = hs[hs.len() / 2].max(1);
        let small: Vec<String> = arches
            .iter()
            .filter(|(_, o)| (rise(o) as f32) < 0.3 * median as f32 || span(o) < 5)
            .map(|(i, o)| format!("{} span {} rise {}", spot(*i, o), span(o), rise(o)))
            .collect();
        if small.len() * 3 >= arches.len() {
            out.push(format!(
                "size check: {} of {} arches are small next to the spires (median spire height {median}; arches should usually rise at least {} and span 6+): {} — enlarge them (taller `height`, wider span, taller pillars under the feet)",
                small.len(), arches.len(), (0.35 * median as f32).ceil(), small.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
            ));
        }
    }

    // Terraces: a tier as tall as the build makes a straight pillar, not a stepped pyramid.
    let coarse: Vec<String> = spires.iter().filter(|(_, o)| o.tier > 1 && o.height / o.tier < 4 && o.radius != o.radius2).map(|(i, o)| format!("{} tier {} height {}", spot(*i, o), o.tier, o.height)).collect();
    if !coarse.is_empty() {
        out.push(format!("size check: `tier` is the number of layers per step, so these give fewer than 4 terraces: {} — use tier 2-4 (height/tier = number of steps) or omit it for a smooth slope", coarse.join("; ")));
    }

    // 3. Identical stamped copies.
    for (name, ops) in [("spire", &spires), ("arch", &arches)] {
        let mut groups: Vec<(String, usize)> = Vec::new();
        for (_, o) in ops.iter() {
            let key = format!("{}|{}|{}|{}|{}|{}|{}|{}", o.radius, o.radius2, o.height, o.jag, o.lean_x, o.lean_z, span(o), o.style.clone().unwrap_or_default());
            match groups.iter_mut().find(|g| g.0 == key) {
                Some(g) => g.1 += 1,
                None => groups.push((key, 1)),
            }
        }
        if let Some((_, n)) = groups.iter().filter(|g| g.1 >= 4).max_by_key(|g| g.1) {
            out.push(format!("size check: {n} {name}s share identical dimensions — vary their height/size/lean so they don't look stamped"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(json: &str) -> Plan {
        Plan::from_text(json).unwrap()
    }

    #[test]
    fn flags_small_thin_and_stamped() {
        let mut ops = String::new();
        for i in 0..4 {
            ops += &format!(r#"{{"type":"spire","block":"stone","x":{},"y":0,"z":0,"radius":4,"height":30}},"#, i * 10);
        }
        ops += r#"{"type":"arch","block":"stone","x1":0,"y1":5,"z1":0,"x2":6,"z2":0,"height":3,"thickness":1},
                  {"type":"arch","block":"stone","x1":0,"y1":5,"z1":9,"x2":6,"z2":9,"height":3,"thickness":1}"#;
        let w = check(&plan(&format!(r#"{{"ops":[{ops}]}}"#)));
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(w.iter().any(|s| s.contains("thin")) && w.iter().any(|s| s.contains("small")) && w.iter().any(|s| s.contains("identical")));
    }

    #[test]
    fn good_proportions_pass() {
        let p = r#"{"ops":[{"type":"spire","block":"stone","x":0,"y":0,"z":0,"radius":4,"height":20},
            {"type":"spire","block":"stone","x":9,"y":0,"z":0,"radius":3,"height":26},
            {"type":"arch","block":"stone","x1":0,"y1":2,"z1":6,"x2":10,"z2":6,"height":9,"thickness":2}]}"#;
        assert!(check(&plan(p)).is_empty());
    }

    #[test]
    fn flags_missing_coordinates() {
        let p = plan(r#"{"ops":[{"type":"box","block":"stone","x1":0,"y1":0,"z1":0,"x2":9,"y2":3},{"type":"box","block":"stone","x1":0,"y1":0,"z1":0,"x2":9,"y2":3,"z2":0}]}"#);
        assert_eq!(p.missing.len(), 1);
        assert!(p.missing[0].contains("z2"));
    }
}
