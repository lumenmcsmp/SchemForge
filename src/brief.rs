//! Assembles the context block sent with every build request: terrain, block set, reference images.

use crate::catalog::BlockSet;
use crate::image_ref::ImageData;
use crate::terrain::Terrain;

pub fn context(terrain: &Terrain, blocks: Option<&BlockSet>, images: &[ImageData]) -> String {
    let mut parts = vec![terrain.describe()];
    if let Some(b) = blocks {
        parts.push(b.describe());
    }
    if !images.is_empty() {
        parts.push(format!(
            "REFERENCE IMAGE{} ATTACHED ({}). Reproduce what {} show: the overall layout and composition, the massing and proportions of each \
             structure, repeated elements (their count and arrangement), silhouettes (spires, arches, stairs), the ground/terrain treatment, \
             and the weathering and vegetation, as faithfully as the block budget allows. Pick a footprint that suits the reference (up to \
             ±48 on x/z) and keep structures to scale with each other. If it is a diorama or island view, also build the ground base \
             (grass top, dirt, stone beneath) under and around the structures with box/scatter ops. Use `arch` (style round/pointed/stepped, thickness 2-3) for arches, `spire` (jag, curve, lean) for \
             tapering rock towers, `terrain` for hills/craters, `stairs` for staircases, `scatter` for rubble/moss/vines/grass tufts, and \
             `scatter` with mode `erode` to weather ruins. For architecture/monuments use `sym` for symmetry, `repeat` for rows/rings, `pyramid` (tier, stairBlock, inverted by swapping radii), floor `pattern`s and cylinder rings. For patterned floors/walls use `tile` with a built-in motif (spiral, meander, fret, diamond…) instead of hand-placing lines. Describe the layout in `summary` first (see rule 8 of the guide). Prefer many \
             varied, individually-shaped features over one repeated stamp.",
            if images.len() > 1 { "S" } else { "" },
            images.iter().map(|i| format!("{}x{}", i.width, i.height)).collect::<Vec<_>>().join(", "),
            if images.len() > 1 { "they" } else { "it" },
        ));
    }
    parts.join("\n\n")
}
