//! Block catalog (every block id of the target game version, extracted from the client jar) and
//! "block set" parsing: turns phrases like "using the broad set of deepslate and waxed copper" into concrete ids.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::OnceLock;

use crate::block::base_id;
use crate::world::Grid;

const RAW: &str = include_str!("blocks.txt");
pub const GAME_VERSION: &str = "26.3";

fn all() -> &'static HashSet<&'static str> {
    static S: OnceLock<HashSet<&'static str>> = OnceLock::new();
    S.get_or_init(|| RAW.lines().map(str::trim).filter(|l| !l.is_empty()).collect())
}

fn strip(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

pub fn is_known(id: &str) -> bool {
    all().contains(strip(id))
}

/// Closest catalog id by shared name segments (for "did you mean").
pub fn suggest(id: &str) -> Option<&'static str> {
    let want: HashSet<&str> = strip(id).split('_').collect();
    RAW.lines()
        .filter_map(|c| {
            let have: HashSet<&str> = c.split('_').collect();
            let inter = want.intersection(&have).count();
            (inter > 0).then(|| (inter as f32 / want.union(&have).count() as f32, c))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(score, _)| *score >= 0.5)
        .map(|(_, c)| c)
}

#[derive(Debug, Clone, Default)]
pub struct BlockSet {
    /// Ids without namespace.
    pub ids: BTreeSet<String>,
    /// (user's term, number of ids it matched)
    pub families: Vec<(String, usize)>,
    /// Terms that matched nothing.
    pub unmatched: Vec<String>,
}

const STOP: &[&str] = &[
    "the", "a", "an", "of", "some", "all", "any", "broad", "wide", "full", "whole", "entire", "range", "set", "sets", "variety",
    "family", "families", "type", "types", "kind", "kinds", "blocks", "block", "material", "materials", "palette", "mostly",
    "mainly", "only", "just", "many", "various", "different", "lots", "plenty", "bunch", "bit", "little", "fully", "completely",
    "from", "like", "such", "as", "in", "on", "to", "for", "this", "that", "these", "those", "it", "its", "their",
];

/// Ids whose underscore-separated segments contain every word of `term` (e.g. "waxed copper" → waxed_cut_copper_stairs).
fn matching(term_words: &[String]) -> BTreeSet<String> {
    let wants_ore = term_words.iter().any(|w| w == "ore" || w == "ores");
    RAW.lines()
        .filter(|id| {
            let segs: Vec<&str> = id.split('_').collect();
            term_words.iter().all(|w| segs.iter().any(|s| s == w || s.strip_suffix('s') == Some(w.as_str()) || w.strip_suffix('s') == Some(*s)))
                && (wants_ore || !segs.contains(&"ore"))
        })
        .map(str::to_string)
        .collect()
}

impl BlockSet {
    /// Parses an explicit spec like `deepslate, waxed copper` (comma / "and" / "&" / "+" separated).
    pub fn from_spec(spec: &str) -> BlockSet {
        let mut set = BlockSet::default();
        let lower = spec.to_lowercase().replace(" and ", ",").replace(" & ", ",").replace(" + ", ",").replace(" plus ", ",").replace(" or ", ",");
        for part in lower.split([',', ';', '/']) {
            let words: Vec<String> = part
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter(|w| !w.is_empty() && !STOP.contains(w))
                .map(str::to_string)
                .collect();
            if words.is_empty() {
                continue;
            }
            // `minecraft:foo` / `foo_bar` style literal ids are taken as-is when they exist.
            let term = words.join(" ");
            let ids = if words.len() == 1 && words[0].contains('_') && is_known(&words[0]) {
                BTreeSet::from([words[0].clone()])
            } else {
                matching(&words.iter().flat_map(|w| w.split('_').map(str::to_string)).collect::<Vec<_>>())
            };
            if ids.is_empty() {
                set.unmatched.push(term);
            } else {
                set.families.push((term, ids.len()));
                set.ids.extend(ids);
            }
        }
        set
    }

    /// Finds a block-set clause in a free-text prompt ("using …", "made of …", "out of …", "with only …").
    pub fn from_prompt(prompt: &str) -> Option<BlockSet> {
        let lower = prompt.to_lowercase();
        let triggers = ["using ", "made of ", "made from ", "built from ", "built of ", "out of ", "with only ", "only with ", "in the style of "];
        let (idx, len) = triggers.iter().filter_map(|t| lower.find(t).map(|i| (i, t.len()))).min()?;
        let clause = &lower[idx + len..];
        let clause = clause.split(['.', '\n', ';']).next().unwrap_or(clause);
        // "…, reference …" / "… with a …" end the block list.
        let clause = ["reference", " with a ", " with an ", " that ", " which ", " featuring "]
            .iter()
            .fold(clause, |c, stop| c.split(stop).next().unwrap_or(c));
        let set = BlockSet::from_spec(clause);
        (!set.ids.is_empty()).then_some(set)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(strip(id))
    }

    pub fn summary(&self) -> String {
        let fam: Vec<String> = self.families.iter().map(|(t, n)| format!("{t} ({n})")).collect();
        let mut s = format!("{} blocks: {}", self.ids.len(), fam.join(", "));
        if !self.unmatched.is_empty() {
            s += &format!("  [no match: {}]", self.unmatched.join(", "));
        }
        s
    }

    /// Prompt text for the model.
    pub fn describe(&self) -> String {
        let list: Vec<&str> = self.ids.iter().map(String::as_str).collect();
        format!(
            "BLOCK SET REQUESTED BY THE USER ({}). Build the structure from these blocks (stairs, slabs, walls, etc. included). \
             Only small natural accents (vines, moss, grass, leaves, flowers, dirt/ground, water) may come from outside the set. \
             Use mix() to blend several of them for texture; use the weathered/variant members (cracked, mossy, cobbled, polished, chiseled, \
             oxidized stages) the way the reference or style suggests. Allowed ids (minecraft: namespace):\n{}",
            self.summary(),
            list.join(" ")
        )
    }
}

/// Natural/ground/foliage blocks that never count against a requested block set.
fn is_accent(id: &str) -> bool {
    const KEYS: &[&str] = &[
        "air", "vine", "leaves", "grass", "fern", "moss", "azalea", "dirt", "mud", "water", "podzol", "gravel", "sand", "clay",
        "flower", "poppy", "dandelion", "cornflower", "tulip", "orchid", "allium", "azure", "daisy", "rose", "peony", "lilac",
        "bush", "sapling", "mushroom", "snow", "ice", "dripleaf", "spore", "roots", "lichen", "sculk", "stone", "andesite", "diorite",
        "granite", "tuff", "cobblestone",
    ];
    let id = strip(id);
    // Plain ground stone may appear as the diorama base; walls/stairs/bricks of it still count.
    let plain_ground = matches!(id, "stone" | "andesite" | "diorite" | "granite" | "tuff" | "cobblestone" | "gravel" | "dirt");
    KEYS.iter().any(|k| id.contains(k)) && (plain_ground || !["stone", "andesite", "diorite", "granite", "tuff", "cobblestone"].iter().any(|k| id.contains(k)))
}

/// Warnings about unknown block ids and (optionally) blocks outside the requested set.
pub fn check_blocks(g: &Grid, allowed: Option<&BlockSet>) -> Vec<String> {
    let mut counts = vec![0usize; g.palette.len()];
    for &i in &g.data {
        counts[i as usize] += 1;
    }
    let mut by_base: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, n) in counts.iter().enumerate().skip(1) {
        *by_base.entry(base_id(&g.palette[i])).or_default() += n;
    }
    let mut out = Vec::new();
    let unknown: Vec<(&str, usize)> = by_base.iter().filter(|(id, _)| !is_known(id)).map(|(id, n)| (*id, *n)).collect();
    if !unknown.is_empty() {
        let items: Vec<String> = unknown
            .iter()
            .map(|(id, n)| match suggest(id) {
                Some(s) => format!("{id} ({n} blocks, did you mean minecraft:{s}?)"),
                None => format!("{id} ({n} blocks)"),
            })
            .collect();
        out.push(format!("unknown block ids (not in Minecraft {GAME_VERSION}): {}", items.join("; ")));
    }
    if let Some(set) = allowed {
        let (mut total, mut off) = (0usize, Vec::new());
        for (id, n) in &by_base {
            if is_accent(id) {
                continue;
            }
            total += n;
            if !set.contains(id) && is_known(id) {
                off.push((*id, *n));
            }
        }
        let off_n: usize = off.iter().map(|o| o.1).sum();
        if total > 0 && off_n * 100 / total >= 5 {
            off.sort_by(|a, b| b.1.cmp(&a.1));
            let items: Vec<String> = off.iter().take(8).map(|(id, n)| format!("{id} ({n})")).collect();
            out.push(format!(
                "{}% of structural blocks are outside the requested block set: {} — replace them with blocks from the set",
                off_n * 100 / total,
                items.join(", ")
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_basics() {
        assert!(is_known("minecraft:waxed_cut_copper_stairs"));
        assert!(!is_known("minecraft:waxed_copper_stairs"));
        assert_eq!(suggest("waxed_copper_stairs"), Some("waxed_cut_copper_stairs"));
    }

    #[test]
    fn parses_the_example_prompt() {
        let set = BlockSet::from_prompt("generate from this reference, using the broad set of deepslate and waxed copper").unwrap();
        assert_eq!(set.families.len(), 2, "{:?}", set.families);
        assert!(set.contains("deepslate_tiles") && set.contains("minecraft:polished_deepslate_stairs"));
        assert!(set.contains("waxed_cut_copper_stairs") && set.contains("waxed_oxidized_copper"));
        assert!(!set.contains("copper_ore") && !set.contains("deepslate_iron_ore"));
        assert!(!set.contains("oak_planks"));
    }

    #[test]
    fn ignores_prompts_without_a_block_clause() {
        assert!(BlockSet::from_prompt("a red castle on a hill").is_none());
        let s = BlockSet::from_spec("deepslate, spaceship");
        assert_eq!(s.unmatched, vec!["spaceship".to_string()]);
    }
}
