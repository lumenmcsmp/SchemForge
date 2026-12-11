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
#   in the prompt: /mode flat|terrain, /seed n, /map, /rounds n, /last, /help
#   builds render in the terminal (truecolor half-blocks) and export .schem/.litematic/.png

# 4. Compile a plan you already have
schemforge compile examples/cottage.json -o out/
```
Output: `<name>.schem`, `<name>.litematic`, `<name>.png`. Set `SCHEMFORGE_OUT` for the MCP default folder (default `~/schematics`).

## Terrain modes
`flat` (default) or `terrain`: a 21x21 heightmap + water mask around the anchor (`--terrain demo` for a simulated hills-and-river scan, or `--terrain scan.json`; format in `src/terrain.rs`). Today the scan is described to the model (ASCII map + heights); real world-scanning and hard terrain anchoring are next.

## Plan DSL
`schemforge guide` prints it: `box walls hollow_box pillars line cylinder sphere set gable_roof lean_to_roof`, palette keys, `mix(id:weight,…)` textures, block states.

## Validation
Flags floating blocks and pop-off placements (standing/hanging lanterns, torches, doors without support).

## Roadmap
Block entities (chests/signs), terrain-aware anchoring from a world/region file (scan → ground-snapping foundations), eval harness/scorer, more primitives (stairs, arches, spiral stairs).
