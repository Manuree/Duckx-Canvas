---
name: duckx-headless
description: Create, edit, lay out, lint, render, and export Duckx Canvas (.duckx v2) documents and image-processing node graphs headlessly via the `duckx-cli` CLI and stdio MCP server. Use whenever automating diagrams, UI cards/frames, image pipelines, or `.duckx` packages without opening the desktop GUI.
---

# Duckx Headless — CLI & MCP Workflow

`duckx-cli` manipulates `.duckx` v2 packages directly through `duckx-core`, `duckx-render`, and `duckx-services` with zero GPU/GUI dependency.

## 1. Interfaces

### Option A — MCP Server (preferred for iterative AI editing)

Start the stdio JSON-RPC 2.0 server bounded to your workspace with optional session logging:

```json
{
  "mcpServers": {
    "duckx": {
      "command": "duckx-cli",
      "args": ["mcp", "--allow-dir", "/path/to/workspace", "--log", "/path/to/workspace/mcp.jsonl"]
    }
  }
}
```

Use `--no-fs` instead of `--allow-dir` to run strictly in-memory without host filesystem reads or writes.

Exposed tools (6 tools total):

- `document` — `{ action: "new" | "open" | "save", path? }`: bind, load, or save a `.duckx` v2 package.
- `exec` — `{ commands, atomic?, sync_metrics?, lint?, save?, preview? }`: execute a JSON command batch (with `"as"` / `"$alias"` references, including `import_share_code`), optionally sync text metrics, lint layout, save `.duckx`, and return an inline PNG image block in **one turn**. Returns `created_bounds` and `sync` (`epoch`, `dirty`, `stale_render`).
- `inspect` — `{ mode?: "summary" | "full" | "get" | "query" | "lint" | "schema" | "sockets" | "share_encode" | "share_decode", keys?, kind?, name?, parent?, in_rect?, full?, code?, keep_local_paths? }`: inspect document state, run the deterministic 2D/graph linter, fetch command/node schemas, or encode/decode node share codes.
- `tx` — `{ action: "undo" | "redo" | "checkpoint" | "rollback" | "list_checkpoints", tag? }`: instant undo/redo or named `.duckx` snapshots before exploratory edits.
- `export` (`render` feature) — `{ out?, paths?, frame?, keys?, scale?, padding?, bg?, inline_image? }`: rasterize canvas objects or a `Frame` to PNG/JPG/WebP/BMP files and/or an inline MCP image block.
- `render_node` (`render` feature) — `{ sink?, out?, format?, inline_image? }`: evaluate an `ImageOutput` node graph, including a `noise` node, and emit an inline image, channel metadata (`channels`, `has_alpha`, `custom_channels`), and/or file output (`png`, `jpeg`, `tiff`, `exr`, `webp`, `bmp`).

### Option B — CLI

```bash
duckx-cli init board.duckx --json
duckx-cli exec board.duckx --commands batch.json --atomic --strict --render preview.png --allow-dir .
duckx-cli lint board.duckx --strict --json
duckx-cli inspect board.duckx --full --json
duckx-cli query board.duckx --kind frame --json
duckx-cli export board.duckx --frame Card --padding 16 --bg "#ffffff" --out card.png --out card.webp
duckx-cli render-node board.duckx --sink FinalOut --out output.tif [--format tiff] [--json]
duckx-cli share encode board.duckx [--keys k1,k2 | --all] [--keep-local-paths] [--json]
duckx-cli share decode "https://duckx.app/#<code>" [--json]
duckx-cli share import board.duckx <code> [--x 200 --y 150] [--out updated.duckx] [--json]
duckx-cli schema [--kind node:levels] --json
duckx-cli sockets --kind image --json
```

#### Semantic Exit Codes
- `0`: success
- `1`: I/O, runtime exec, render, OCR, not-found, or exists error
- `2`: CLI usage or JSON parse error
- `3`: `--strict` lint check failed (`OVERFLOW_FRAME`, `SIBLING_OVERLAP`, `DEGENERATE_BOUNDS`, `ZERO_SIZE`, `MISSING_ASSET`, `UNCONNECTED_SINK`)
- `4`: filesystem sandbox violation (`--no-fs` or path escaped `--allow-dir`)

---

## 2. Token-Efficient Modeling Workflow

1. **Use 1-turn fused `exec` calls.** Combine `exec` with `lint: true`, `save: true`, and `preview: { "frame": "Card", "padding": 16 }` so edits, validation, saving, and visual feedback finish in one round-trip.
2. **Bind aliases with `"as"` and reference `"$alias"`.** You never need to pre-allocate object keys when wiring objects, parents, or node graphs.
3. **Avoid manual coordinate math.** Create frames and elements first, then run `stack_layout` (`direction: "row" | "column"`, `gap`, `padding`, `fit_frame: true`) and `place_relative` (`right_of`, `left_of`, `below`, `above`, `inside_center`, `inside_top_left`, etc.) so siblings never overlap or overflow their parent frame.
4. **Gate risky changes with `tx` checkpoints.** Before large layout refactors, call `tx({ action: "checkpoint", tag: "before_hero" })`; roll back with `tx({ action: "rollback", tag: "before_hero" })` if the rendered preview looks off.

---

## 3. Verified Recipes

### UI Card Frame (`stack_layout` + `fit_frame` + `place_relative`)

```json
[
  { "cmd": "add_frame", "name": "Card", "x": 40, "y": 40, "width": 200, "height": 100, "corner_radius": 12, "fill": { "r": 0.98, "g": 0.98, "b": 0.99, "a": 1.0 }, "as": "card" },
  { "cmd": "add_text", "name": "Title", "text": "Release Checklist", "width": 260, "font_size": 22, "parent_key": "$card", "as": "title" },
  { "cmd": "add_rect", "name": "Banner", "width": 260, "height": 80, "corner_radius": 8, "fill": { "r": 0.16, "g": 0.45, "b": 0.92, "a": 1.0 }, "parent_key": "$card", "as": "banner" },
  { "cmd": "add_text", "name": "CtaText", "text": "Ship v2", "width": 120, "font_size": 16, "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "parent_key": "$card", "as": "cta" },
  { "cmd": "stack_layout", "keys": ["$title", "$banner"], "direction": "column", "gap": 12, "padding": 20, "frame_key": "$card", "fit_frame": true },
  { "cmd": "place_relative", "key": "$cta", "anchor_key": "$banner", "relation": "inside_center" }
]
```

### Image Processing Node Graph (`$alias` + `connect_by_keys`)

```json
[
  { "cmd": "add_node", "name": "Color", "kind": "rgb_color", "params": { "r": 64.0, "g": 140.0, "b": 230.0 }, "x": 0, "y": 0, "as": "src" },
  { "cmd": "add_node", "name": "Levels", "kind": "levels", "params": { "gamma": 1.4 }, "x": 280, "y": 0, "as": "lvl" },
  { "cmd": "add_node", "name": "FinalOut", "kind": "image_output", "x": 560, "y": 0, "as": "sink" },
  { "cmd": "connect_by_keys", "from_key": "$src", "from_socket": "image", "to_key": "$lvl", "to_socket": "image" },
  { "cmd": "connect_by_keys", "from_key": "$lvl", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
]
```

### Noise node

`kind: "noise"` writes a procedural image. With no image wired, `width` and `height` are the bitmap. A wired `image` sets that size. A non-zero `warp_strength` warps the field from that image. `render_node` evaluates the `image_output` sink.

```json
[
  { "cmd": "add_node", "name": "Grain", "kind": "noise", "params": { "width": 256, "height": 256, "seed": 7, "scale": 4.0, "kind": "perlin" }, "as": "noise" },
  { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
  { "cmd": "connect_by_keys", "from_key": "$noise", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
]
```

```bash
duckx-cli render-node board.duckx --sink Out --out noise.png
```

### Multi-Layer Compositing (`blending_effect` / "Layers")

- `kind: "blending_effect"` (UI title `"Layers"`) composites up to 8 bottom-to-top layers (`layers: [{ name, mode, opacity, visible, collapsed }, ...]`). The bottom-most visible layer acts as the base canvas and defines output dimensions.
- Layer 0 (bottom/Base) binds to `image_a` / `opacity_0`; layer 1 binds to `image_b` / `opacity`; layers `2..7` bind to `layer_2..layer_7` / `opacity_2..opacity_7`.
- Use `reorder_blend_layer` (`{ key, from_index, to_index }`) and `remove_blend_layer` (`{ key, index }`) to reorder or remove layers while automatically shifting connected image and opacity/mask wires.

### Vector Path Point Operations (`merge_path_points`, `align_path_points`, `distribute_path_points`)

- Address anchors with `{ "contour": 0, "anchor": 0 }`.
- `merge_path_points` (`{ key, points }`) welds adjacent anchors, closes an open contour from its endpoints, or joins two open contours at their endpoints.
- `align_path_points` (`{ key, points, kind, key_point? }`) aligns 2+ anchors along `left | center_h | right | top | center_v | bottom` in world space (pinning optional `key_point` stationary); `distribute_path_points` (`{ key, points, kind }`) spaces 3+ anchors evenly (`horizontal | vertical`).
