# SchemForge

Prompt → Minecraft schematic. Claude designs the build as a compact JSON plan of primitives; a fast Rust compiler turns it into `.schem` (Sponge v3, WorldEdit/FAWE) and `.litematic` (Litematica) files, validates it and renders an isometric preview.

Merges the ideas of [minecraft-builder-claude-mcp-server](https://github.com/joshdevous/minecraft-builder-claude-mcp-server) (MCP + schematic export) and [Milopadma/sightbuild](https://github.com/Milopadma/sightbuild) (primitive DSL, `mix()` texturing, roofs, quality-driven prompting; MIT), rewritten from scratch in Rust.

## Why it's fast / cheap
- Claude emits ~50 primitive ops instead of thousands of per-block coordinates (no truncation, far fewer tokens).
- Deterministic compiler: 400-block cottage compiles + exports in well under a millisecond; dense palette-indexed grid, varint/bit-packed output.
- The constant guide is prompt-cached (`generate`).

## Usage
```bash
cargo build --release

# 1. MCP server — no API key; Claude Code / Desktop writes the plan
claude mcp add schemforge -- /path/to/schemforge serve
#   tools: schemforge_guide, build_structure (returns stats, warnings and a preview image to iterate on)

# 2. Standalone — Claude API
ANTHROPIC_API_KEY=... schemforge generate "cozy medieval cottage with a stone turret" -o out/

# 3. Interactive demo (uses your Claude Code login — no API key)
schemforge demo                       # fresh context per build
schemforge demo --attach              # fork the latest Claude Code session in this dir (keeps its context)
schemforge demo --session <id>        # ...or a specific one
schemforge demo --api                 # Anthropic API instead (ANTHROPIC_API_KEY)
#   in the prompt: /stop (or Ctrl+C) kills the model mid-run, /view opens the 3D viewer, /usage shows tokens,
#   /mode flat|terrain, /seed n, /map, /rounds n, /last, /quit, /help
#   builds render in the terminal (truecolor half-blocks) and export .schem/.litematic/.png

# 4. 3D viewer for any .schem / .litematic / plan .json (self-contained WebGL, no assets)
schemforge view build.litematic       # orbit/pan/zoom; `schemforge demo --view` pushes every new build to the tab live

# 5. Compile a plan you already have
schemforge compile examples/cottage.json -o out/
```
## Output layout
Builds never overwrite each other: every build gets its own folder under the base dir (`-o`, default `out/`; MCP default `$SCHEMFORGE_OUT` or `~/schematics`):
```
out/
  20261211-000251_mossy_test_cottage/
    mossy_test_cottage.schem  .litematic  .png   # exports + preview
    plan.json                                     # the plan the model wrote
    meta.json                                     # prompt, terrain, backend, tokens/cost, time, size, warnings
  latest -> 20261211-000251_mossy_test_cottage    # symlink to the newest
```
`schemforge list` (or `/list` in the demo) shows saved builds; `schemforge view out/latest` opens one.

## Reference images + block sets
```bash
schemforge generate "generate from this reference, using the broad set of deepslate and waxed copper" --image ref.png
schemforge demo --image ref.png        # or in the prompt: /image ~/Pictures/ref.png, /blocks deepslate, waxed copper
```
- **Images** are downscaled to ≤1568px and sent with the first message (API content blocks, or Claude Code stream-json). `/image clear` removes them.
- **Block sets** are detected from phrases like "using …", "made of …", "out of …" (or fixed with `--blocks` / `/blocks`) and resolved against the real block registry of the game version (`src/blocks.txt`, extracted from the 26.3 client jar): "waxed copper" → every `waxed_*copper*` id, "deepslate" → every deepslate id (ores excluded). The model gets the exact allowed id list.
- **Checks** feed the repair loop: unknown block ids (with "did you mean"), and structural blocks outside the requested set (natural accents like grass/vines/dirt are exempt).
- New primitives for organic/ruined builds: `arch`, `spire` (tapered towers), `scatter` (`place` rubble/moss, `erode` weathering, `replace` retexture).

## Viewer
Colour-only (no textures, so no Minecraft assets are needed) but shapes are approximated: stairs, slabs, fences/lanterns, carpets, plants, translucent glass. Unlike [schematicwebviewer](https://github.com/enginehub/schematicwebviewer) it does not render real textures or models.

## Cancel & usage
`/stop` or Ctrl+C during a build kills the `claude` subprocess (or drops the API stream), which stops the model; a cancelled repair round keeps the best build so far. Token usage is shown per build and per session (`/usage`); Claude Code runs also report cost. A cancelled Claude Code run reports no usage (it only reports at the end).

## Terrain modes
`flat` (default) or `terrain`: a 21x21 heightmap + water mask around the anchor (`--terrain demo` for a simulated hills-and-river scan, or `--terrain scan.json`; format in `src/terrain.rs`). Today the scan is described to the model (ASCII map + heights); real world-scanning and hard terrain anchoring are next.

## Plan DSL
`schemforge guide` prints it: `box walls hollow_box pillars line cylinder sphere set gable_roof lean_to_roof`, palette keys, `mix(id:weight,…)` textures, block states.

## Validation
Flags floating blocks and pop-off placements (standing/hanging lanterns, torches, doors without support).

## Roadmap
Block entities (chests/signs), terrain-aware anchoring from a world/region file (scan → ground-snapping foundations), eval harness/scorer, more primitives (stairs, arches, spiral stairs).

### Visual rounds

With a reference image, `--visual-rounds N` (default 1; `/visual N` in the demo) renders the build, shows the model that render next to the reference and asks for a corrected plan. A revision is kept only if it doesn't truncate the build or add many warnings.

### Shape primitives for references

`arch` (`style`: round / pointed / stepped), `spire` (`jag`, `curve`, `leanX/leanZ`), `terrain` (hills, plateaus, ridges, craters with a grass top layer), `stairs` (filled staircase runs) and `ragged` tops on `box`/`walls`. See `schemforge guide`.

### Preview renderer

`<build>.png` is a textured isometric render that looks like the game: real block textures, biome-tinted grass/leaves/water, stairs/slabs/fences/walls/panes/doors/carpets/plants as proper shapes, ambient occlusion and a soft sun shadow. Textures are read at runtime from your own Minecraft client jar (auto-detected under PrismLauncher / `.minecraft`; override with `SCHEMFORGE_TEXTURES=/path/to/client.jar`) and are never bundled. Without a jar it falls back to flat colours.

### Proportion checks

Besides floating blocks and unknown ids, the repair loop flags plan-level size problems: hairline arches (thickness < 2), arches that are small next to the spires around them, and many identical stamped spires/arches.

### Monument-scale primitives

For big architecture (temples, plazas, pyramids): `sym` on any op (`x`, `z`, `xz`, `rot2`, `rot4`, `d4`) mirrors/rotates everything it builds, including stair/fence facings; `repeat` stamps sub-ops in rows, rings or at listed offsets; `box`/`walls` take `block2` + `pattern` (dots, stripes, grid, checker, diag, layers); `cylinder` with `radius2` makes rings; `pyramid` (alias of `spire`) supports `tier` terraces, hollow `thickness`, inverted shapes and `stairBlock` sloped edges; plan-level `"floating": true` for levitating builds. The compiler also warns when a coordinate such as `z2` is missing from an op (it would silently default to 0).

`schemforge inspect <file> [--layers] [--slice y] [--rot n]` prints stats, a per-layer summary or a top-down map, and renders a textured PNG of any `.schem`/`.litematic`, handy for studying existing builds.

`rim` (stair/slab ledges, cornices, coping with correct corner shapes), `stairs` with `rail` flanks (ramps), thick/decked `hollow_box`, thick `walls`, banded pyramids (`pattern: tiers`) and decked hollow pyramids round out the monument toolkit; battlements and pilaster facades are `walls` + `block2` + `pattern` recipes (see the guide).

The visual repair rounds also send a **colour-balance comparison** (share of dark/gray/copper/green… pixels in the reference vs your render) so the model fixes wrong dominant materials. `schemforge inspect build.litematic --vs reference.png` prints the same comparison; `--cut-above N` renders a cutaway to look inside hollow shells.

### Patterns (`tile`)

Repeatable pattern fills for floors and walls: `{"type":"tile","motif":"spiral","period":9,"scale":2,"flip":"u","block":"waxed_cut_copper","block2":"deepslate_tiles",...}`. Built-in motifs: spiral, spiral_round, meander, fret, diamond, chevron, wave, concentric, checker, brick, cross, step (`schemforge motifs` previews them), or your own `rows` + `legend`. Options: `scale`, `gap`, `center`, `flip`, `dx`/`dy`, three materials (`block` lines, `block2` field, `block3` accents).
