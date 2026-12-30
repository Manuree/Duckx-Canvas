---
name: duckx-headless
description: Create, edit, lay out, lint, render, and export Duckx Canvas (.duckx v4) documents and image-processing node graphs headlessly via the `duckx-cli` CLI and stdio MCP server. Use whenever automating diagrams, UI cards/containers, image pipelines, or `.duckx` packages without opening the desktop GUI.
---

# Duckx Headless — CLI & MCP Workflow

`duckx-cli` manipulates `.duckx` v4 packages directly through `duckx-core`, `duckx-render`, and `duckx-services` with zero GPU/GUI dependency. Version-4 stores each Container (`Frame`) as a nested `containers/<slug>_<key>/` folder using local coordinates (`container.json`, `objects/`, `graph/nodes.json`, `graph/wires.json`) while keeping deduplicated `assets/` and `cache/` shared at root. Version-2 and version-3 files still open; saving writes v4. Damaged packages open through the same recovery loader as the desktop app: `inspect --json` and MCP `document.open` include a `recovery` report, and Save keeps unrecovered bytes under `recovery/`.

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
Add `--attach` (or `--attach <file|instance_id>`) to connect directly to a running Duckx Canvas desktop window in real time with a zero-token derived AI cursor and decoupled playback queue.
For non-vision / local models with smaller context windows, add `--profile compact` (exposes only `document`, `exec`, `inspect`, `tx`; defaults to raw compact text output; suppresses all inline base64 images) and/or `--no-images`. Unknown tool arguments are rejected with the valid argument list.

Exposed tools (8 tools total):

- `document` — `{ action: "new" | "open" | "save" | "instances" | "attach" | "detach", path?, target?, allow_recovery? }`: bind, load, or save a `.duckx` v3 package, or attach/detach the live loopback bridge to a running Duckx Canvas desktop window. Refuses to overwrite a package opened with recovery abnormalities unless `allow_recovery: true`.
- `exec` — `{ commands, atomic?, sync_metrics?, lint?, strict?, text?, save?, allow_recovery?, preview?, label?, agent_name?, color?, instant? }`: execute a JSON command batch (with `"as"` / `"$alias"` bindings and unique `ref` selectors like `"Parent/Child"`, `"Name"`, or `"Name#key"`, including `copy_by_keys`, `cut_by_keys`, `paste`, `duplicate_by_keys`, `delete_by_keys`, and `import_share_code`), optionally sync text metrics, lint layout, save `.duckx`, and return an inline PNG image block in **one turn** (`preview` works in both headless and live attached modes via `LiveRequest::Export`). Every `exec` returns bound `"aliases"` (when non-empty), a compact delta `observation` (`+`/`~`/`-` + `unchanged(N)` + signed parent-frame margins `T,R,B,L`, using exact tight curve bounds) and a zero-token-when-clean `critique` field when errors/warnings exist. Pass `strict: true` to atomically roll back on lint errors/warnings (works in both headless and live modes), and `text: true` to return raw compact text without a JSON wrapper. When attached to a desktop window, optional `label` appears on the derived AI cursor badge (0 extra motion tokens), optional `color` sets the cursor/badge fill (hex or preset name; border is automatically white on Light / black on Dark, and badge text contrast is auto-selected), and `instant: true` skips playback animation. Returns `created_bounds` (tight curve bounds) and `sync` (`epoch`, `dirty`, `stale_render`).
- `inspect` — `{ mode?: "observe" | "spatial" | "map" | "summary" | "full" | "context" | "viewport" | "get" | "query" | "lint" | "schema" | "sockets" | "flows" | "clipboard" | "share_encode" | "share_decode", ref?, tree?, keys?, kind?, cmd?, name?, parent?, in_rect?, in_viewport?, width?, height?, full?, sockets?, text?, code?, keep_local_paths? }`: inspect document state (optionally scoped by `ref`: `"file.duckx/Parent/Object"` or `"Name#key"`, with `tree: true` to include descendants in `get`; `sockets` defaults to `false` so only nodes and wired objects emit socket lists), emit a compact non-vision spatial overview (`observe`, or `text: true` on `summary`/`context`/`get`/`query`/`lint` for raw unescaped lines including parent margins and `off_view` flags), read the active viewport bounds/center/zoom and visible object count/list (`viewport`; pass `in_viewport: true` to restrict `observe`/`spatial`/`map`/`query` to objects intersecting the active viewport), compute the 2D spatial relation/occlusion graph (`spatial`: containment margins, z-ordered `OCCLUDES_TEXT`/`OVERLAPS`, and nearest `RIGHT_OF`/`BELOW` gaps & alignment), render a semantic ASCII minimap (`map`, optional `width`/`height` grid dims and `in_rect`, with `!` overlap markers and tag-to-key legend), read live desktop editor context (`context`: viewport, user selection, tool, mode, `object_count`, `visible_object_count`, playback queue), run the deterministic 2D/graph linter, fetch command/node schemas (pass `kind` or `cmd` to filter a single command), inspect sockets (`mode: "sockets"` accepts `ref`, `name`, or `keys` in both headless and live modes in addition to `kind`), read the flow relationship graph (`flows`; `text: true` returns one line per edge), inspect the active clipboard bundle (`clipboard`; pass `full: true` to include `bundle_base64`), or encode/decode node share codes.
- `tx` — `{ action: "undo" | "redo" | "checkpoint" | "rollback" | "list_checkpoints", tag? }`: instant undo/redo or named `.duckx` snapshots before exploratory edits (works in both headless and live attached modes).
- `export` (`render` feature) — `{ out?, paths?, ref?, container?, frame?, keys?, scale?, padding?, bg?, inline_image? }`: rasterize canvas objects, an object `ref` (automatically including internal flows whose endpoints both lie inside the subtree), or a `Container` (`container`, alias `frame`) to PNG/JPG/WebP/BMP/TGA/QOI/TIFF/SVG files and/or an inline MCP image block (works in both headless and live attached modes via `LiveRequest::Export`).
- `render_node` (`render` feature) — `{ sink?, out?, format?, max_edge?, plugins_dir?, models_dir?, inline_image? }`: evaluate an `ImageOutput` node graph (works in both headless and live attached modes via `LiveRequest::RenderNode`, including Python plugin nodes and `noise` nodes), and emit an inline image, channel metadata (`channels`, `has_alpha`, `custom_channels`), and/or file output (`png`, `jpeg`, `tiff`, `exr`, `webp`, `bmp`, `tga`, `qoi`, `hdr`, `pnm`). Pass `max_edge` (e.g. `1024`) for fast iterative previews.
- `plugins` (`plugins` feature) — `{ action: "list" | "enable" | "disable" | "remove" | "check" | "run" | "run_script" | "dispatch_events" | "import", id?, target_kind?: "node" | "tool" | "object" | "script" | "ui_event", file?, importer?, inputs?, params?, full?, plugins_dir?, models_dir? }`: manage and run Python add-on nodes, tools, `duckx.Object` renderers, `duckx.Script` canvas scripting actions (`ctx.doc` + `ctx.exec(...)` applied atomically in 1 undo step), `addon.on_event` `SessionEvent` hooks, `duckx.Importer` format plugins, and declarative `ui_event` handlers.
- `presets` (`plugins` feature) — `{ action: "list" | "save" | "apply" | "remove", id?, name?, tool_id?, keys?, dir?, x?, y? }`: manage and stamp reusable Workflow Tool Presets into the live MCP session.

### Option B — CLI

```bash
duckx-cli init board.duckx --json
duckx-cli exec [<file.duckx>] (--commands <batch.json|inline|-> | --commands-json <json>) [--atomic] [--strict] [--text] [--allow-recovery] [--render preview.png] [--render-bg "#ffffff"] [--render-padding 16] [--render-scale 2] [--live] [--live-target|--target|-t <id|file>] [--agent <name>] [--color <hex|name>] [--label "Header"] [--instant] [--allow-dir .]
duckx-cli live <list|ping|context|viewport|flush|undo|redo|checkpoint|rollback|list-checkpoints|save> [...] [--target|--live-target|-t <id|file>] [--text] [--json]
duckx-cli <subcommand> --help   # per-subcommand usage (also: duckx-cli help <subcommand>)
duckx-cli mcp --attach [auto|<id|file>] [--profile full|compact] [--no-images]
duckx-cli lint [<file.duckx>] --strict [--no-overlap] [--no-overflow] [--no-text-overflow] [--no-contrast] [--no-flow-crossing] [--live] [--live-target|--target|-t <id|file>] --json
duckx-cli inspect [<file.duckx>[/<object>]] [--full] [--sockets] [--text] [--live] [--live-target|--target|-t <id|file>] --json
duckx-cli spatial [<file.duckx>[/<object>]] [--text | --json] [--live] [--live-target|--target|-t <id|file>]
duckx-cli map [<file.duckx>[/<object>]] [--width 56] [--height 20] [--in-rect x,y,w,h] [--in-viewport] [--live] [--live-target|--target|-t <id|file>]
duckx-cli get [<file.duckx>[/<object>]] [--ref <selector> | --keys k1,k2 | --names n1,n2] [--tree] [--sockets] [--text] [--live] [--live-target|--target|-t <id|file>] --json
duckx-cli flows [<file.duckx>[/<object>]] [--ref <selector>] [--text] [--live] [--live-target|--target|-t <id|file>]
duckx-cli query [<file.duckx>] [--kind frame] [--name <substr>] [--parent <key|root>] [--in-rect x,y,w,h] [--in-viewport] [--full] [--sockets] [--text] [--live] [--live-target|--target|-t <id|file>] --json
duckx-cli export [<file.duckx>[/<object>]] --out header.png [--ref <selector>] [--container|--frame Card] [--padding 16] [--bg "#ffffff"] [--live] [--live-target|--target|-t <id|file>]
duckx-cli import board.duckx --from input.dxtxt [--out updated.duckx] [--params <json>] [--plugins-dir <dir>] [--no-fs | --allow-dir <dir>] [--json]
duckx-cli image extract-frame board.duckx --key <anim-key> [--frame 0] [--out updated.duckx] [--json]
duckx-cli render-node [<file.duckx>] [--sink <key-or-name>] --out output.tif [--format tiff|exr|tga|qoi|hdr|pnm] [--max-edge <px>] [--plugins-dir <dir>] [--models-dir <dir>] [--live] [--live-target|--target|-t <id|file>] [--json]
duckx-cli ai run <file.duckx> --node <key-or-name> [--provider <id>] [--model <id>] [--out <out.duckx>] [--out-files-dir <dir>] [--no-fs | --allow-dir <dir>] [--allow-recovery] [--json]  # wire a `prompt` node (`text`, `attachments: [{ kind: "canvas_object", key }, { kind: "file", path }]`) to the `ai` node's `prompt` socket
duckx-cli share encode board.duckx [--keys k1,k2 | --all] [--keep-local-paths] [--json]
duckx-cli share decode "https://duckx.app/#<code>" [--json]
duckx-cli share import board.duckx <code> [--x 200 --y 150] [--out updated.duckx] [--json]
duckx-cli clipboard copy [<file.duckx>] (--keys k1,k2 | --ref <sel>) [--out clip.duckxclip] [--live] [--live-target|--target|-t <id|file>] [--no-fs | --allow-dir <dir>] [--json]
duckx-cli clipboard cut [<file.duckx>] (--keys k1,k2 | --ref <sel>) [--out clip.duckxclip] [--save-doc updated.duckx] [--allow-recovery] [--live] [--live-target|--target|-t <id|file>] [--no-fs | --allow-dir <dir>] [--json]
duckx-cli clipboard paste [<file.duckx>] [--from clip.duckxclip] [--x <f32>] [--y <f32>] [--offset-x <f32>] [--offset-y <f32>] [--in-place] [--out updated.duckx] [--allow-recovery] [--live] [--live-target|--target|-t <id|file>] [--no-fs | --allow-dir <dir>] [--json]
duckx-cli clipboard inspect --live [--live-target|--target|-t <id|file>] [--full] [--json]
duckx-cli rasterize [<file.duckx>[/<object>]] [--ref <sel> | --keys k1,k2] [--format png|jpeg|webp] [--scale 2] [--padding 0] [--replace] [--name <str>] [--out updated.duckx] [--allow-recovery] [--live] [--live-target|--target|-t <id|file>] [--json]
duckx-cli schema [--kind node:levels | --cmd add_path] --json
duckx-cli sockets [<file.duckx> (--key <key> | --name <name>) | --kind <kind> | --live (--ref <selector> | --key <key> | --name <name>)] [--live-target|--target|-t <id|file>] --json
duckx-cli ocr <image.png | file.duckx --node <key-or-name>> [--engine auto|openthaiv2|ppocrv6|ocrs|ai] [--provider <id>] [--model <id>] [--mode plain|markdown] [--out <out.duckx>] [--allow-recovery] [--json]
duckx-cli models [--category ocr|checkpoints|diffusion_models|vae|loras|upscale|vlm|embeddings|custom] [--root <dir>] [--json]
duckx-cli plugins <list|install|enable|disable|remove|check|run|run-script|check-builtin|update-builtin|runtime|setup-venv|install-deps> [...] [--json]
duckx-cli plugins run <type_id> [--tool|--object|--script] [--inputs <json>] [--params <json>] [--json]
duckx-cli plugins run-script <script_id> <file.duckx> [--params <json>] [--out <out.duckx>] [--no-fs | --allow-dir <dir>] [--json]
duckx-cli presets <list|save|apply|remove> [...] [--json]
```

#### Semantic Exit Codes
- `0`: success
- `1`: I/O, runtime exec, render, OCR, not-found, or exists error
- `2`: CLI usage or JSON parse error
- `3`: `--strict` lint check failed (`OVERFLOW_FRAME`, `SIBLING_OVERLAP`, `OCCLUDED_TEXT`, `TEXT_OVERFLOW`, `LOW_CONTRAST`, `FLOW_CROSSES_OBJECT`, `DEGENERATE_BOUNDS`, `ZERO_SIZE`, `MISSING_ASSET`, `UNCONNECTED_SINK`, `FLOW_DETACHED`); `FLOW_POINTER_UNLABELED` is info only
- `4`: filesystem sandbox violation (`--no-fs` or path escaped `--allow-dir`)
- `5`: package recovery / version safety refusal (the file opened with recovery abnormalities OR was saved by a newer Duckx Canvas `app_version` than `duckx-cli --version`; never pass `--allow-recovery` automatically — rebuild/update `duckx-cli`, inspect with `inspect --json`, and report to the user)

> **Safety notes:** Always prefer `duckx-cli` from `PATH` (or Live Bridge `--attach` / `--live` when the desktop app is open) over an un-rebuilt `target\debug\duckx-cli.exe`. Every in-place mutation automatically rotates a backup copy into `<config_dir>/recovery/cli-backups/` (latest 20 files). Check your binary version anytime with `duckx-cli --version`.

---

## 2. Token-Efficient Modeling Workflow

1. **Use 1-turn fused `exec` calls.** Combine `exec` with `lint: true`, `save: true`, and `preview: { "frame": "Card", "padding": 16 }` so edits, validation, saving, and visual feedback finish in one round-trip.
2. **Bind aliases with `"as"` and reference `"$alias"`.** You never need to pre-allocate object keys when wiring objects, parents, or node graphs.
3. **Avoid manual coordinate math.** Create frames and elements first, then run `stack_layout` (`direction: "row" | "column"`, `gap`, `padding`, `fit_frame: true`) and `place_relative` (`right_of`, `left_of`, `below`, `above`, `inside_center`, `inside_top_left`, etc.) so siblings never overlap or overflow their parent frame.
4. **Gate risky changes with `tx` checkpoints.** Before large layout refactors, call `tx({ action: "checkpoint", tag: "before_hero" })`; roll back with `tx({ action: "rollback", tag: "before_hero" })` if the rendered preview looks off.
5. **Inspect `<file.duckx>/<object>` references in one pass.** Start with `inspect "<file.duckx>/<object>" --full --json` (returns subtree items, payloads, and touching flows in one call without socket noise; add `--sockets` / `sockets: true` only when needed). Pair with `export "<file.duckx>/<object>"` (or MCP `export { ref, inline_image: true }`) whenever the subtree contains images, paths, or annotated visual layouts — `export` automatically includes flows whose endpoints both lie inside the exported subtree.

---

## 3. Verified Recipes

### UI Card Container (`add_container` + `stack_layout` + `fit_container` + `place_relative`)

> Backward-compatibility aliases: `add_frame`, `"kind": "frame"`, `--frame`, `frame_key`, and `fit_frame` remain fully accepted everywhere.

```json
[
  { "cmd": "add_container", "name": "Card", "x": 40, "y": 40, "width": 200, "height": 100, "corner_radius": 12, "fill": { "r": 0.98, "g": 0.98, "b": 0.99, "a": 1.0 }, "as": "card" },
  { "cmd": "add_text", "name": "Title", "text": "Release Checklist", "width": 260, "font_size": 22, "parent_key": "$card", "as": "title" },
  { "cmd": "add_rect", "name": "Banner", "width": 260, "height": 80, "corner_radius": 8, "fill": { "r": 0.16, "g": 0.45, "b": 0.92, "a": 1.0 }, "parent_key": "$card", "as": "banner" },
  { "cmd": "add_text", "name": "CtaText", "text": "Ship v2", "width": 120, "font_size": 16, "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "parent_key": "$card", "as": "cta" },
  { "cmd": "stack_layout", "keys": ["$title", "$banner"], "direction": "column", "gap": 12, "padding": 20, "container_key": "$card", "fit_container": true },
  { "cmd": "place_relative", "key": "$cta", "anchor_key": "$banner", "relation": "inside_center" }
]
```

### ASCII Artboard (`ascii_image_convert` + `ascii_edit`)

```json
[
  { "cmd": "ascii_image_convert", "image_key": "$img", "charset": "braille", "dither": "floyd_steinberg", "width": 48, "name": "Hero ASCII", "as": "board" },
  { "cmd": "ascii_edit", "key": "$board", "op": "banner", "text": "HI!", "font": "slim", "x": 1, "y": 1 },
  { "cmd": "ascii_edit", "key": "$board", "op": "stamp", "stamp": "button", "style": "rounded", "x": 1, "y": 5 },
  { "cmd": "ascii_edit", "key": "$board", "op": "trim", "padding": 1 },
  { "cmd": "ascii_layer", "key": "$board", "action": "add", "layer_type": "rect", "x": 1, "y": 1, "width": 16, "height": 7, "fill": "░", "stroke": "light", "border_radius": 1, "shadow": true }
  // `fill` accepts `"none"`, `"blank"`, any single char, or `"gradient:<horizontal|vertical|diagonal_down|diagonal_up|radial>:[reverse:]<ramp>"` (e.g. `"gradient:horizontal:█▓▒░ "`)
]
```

### Image Processing Node Graph (`$alias` + `connect_by_keys`)

```json
[
  { "cmd": "add_node", "name": "Color", "kind": "color", "params": { "r": 0.25, "g": 0.55, "b": 0.9, "a": 1.0 }, "x": 0, "y": 0, "as": "src" },
  { "cmd": "add_node", "name": "Levels", "kind": "levels", "params": { "gamma": 1.4 }, "x": 280, "y": 0, "as": "lvl" },
  { "cmd": "add_node", "name": "FinalOut", "kind": "image_output", "x": 560, "y": 0, "as": "sink" },
  { "cmd": "connect_by_keys", "from_key": "$src", "from_socket": "image", "to_key": "$lvl", "to_socket": "image" },
  { "cmd": "connect_by_keys", "from_key": "$lvl", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
]
```

### Boolean, Logic & Conditional nodes (`boolean`, `logic`, `compare`, `if_else`)

All four live under category `math` (`"Math & Logic"`), subcategory `boolean_logic` (`"Boolean & Logic"`). `NodeKind::Logic` also accepts alias `"boolean_math"`.

- `kind: "boolean"` — `{ "value": bool }`. Outputs `value` (`Bool`).
- `kind: "logic"` — `{ "op": "and"|"or"|"not"|"nand"|"nor"|"xnor"|"xor"|"imply"|"nimply", "a": bool, "b": bool }`. Unary `not` exposes only `a` and `result`.
- `kind: "compare"` — `{ "data_type": "number"|"vec2"|"color"|"text", "op": "less_than"|"less_equal"|"greater_than"|"greater_equal"|"equal"|"not_equal", "vec_mode": "element_wise"|"length"|"average", "epsilon": f32, "a_num", "b_num", "a_vec", "b_vec", "a_color", "b_color", "a_text", "b_text" }`. Outputs `result` (`Bool`). Exposes `epsilon` socket when `op` is `equal`/`not_equal` on `number`/`vec2`/`color`.
- `kind: "if_else"` — `{ "data_type": "image"|"number"|"bool"|"text"|"color"|"vec2"|"path"|"object", "condition": bool, "true_value", "false_value" }`. Routes `condition` (`Bool`) between `true` and `false` onto `result`. Only the active branch is collected and evaluated during `render_node`.

### Photo Editing & Extended Filter Nodes

Image Processing nodes are organized into 4 subcategories (`color_tone`, `detail_effects`, `geometry_lens`, `composite_matte`) and propagate an internal `f32` linear-light buffer across chained photo stages:

- **Color & Tone:** `light` (`exposure`, `contrast`, `highlights`, `shadows`, `whites`, `blacks`, `strength`), `white_balance` (`temperature`, `tint`, `vibrance`, `saturation`, `strength`), `tone_curve` (`master`/`red`/`green`/`blue`/`luma` spline points, `strength`), `color_mixer` (8-band HSL `bands`, `strength`), `color_grading` (`shadows`/`midtones`/`highlights`/`global` wheels, `blending`, `balance`, `strength`), `color_calibration` (`shadow_tint`, RGB primary hue/sat, `strength`), `black_and_white` (8-band filter weights, `tint_amount`, `tint_hue`, `strength`), `lut_3d` (`.cube` `path` checked against `FsPolicy`, `intensity`, `interpolation: "tetrahedral"|"trilinear"`, `strength`).
- **Detail & Effects:** `presence` (`texture`, `clarity`, `dehaze`, `strength`), `sharpen` (`amount`, `radius`, `detail`, `masking`, `strength`), `denoise` (`luminance`, `color`, `detail`, `strength`), `vignette`, `film_grain`, `glow` (incl. warm `halation`), plus `filters` extended with `"high_pass"`, `"maximum"` (circular dilate), and `"minimum"` (circular erode).
- **Geometry & Lens:** `crop_straighten` (`aspect`, `left`/`top`/`right`/`bottom`, `straighten`, `flip_h`, `flip_v`), `lens_correction` (`distortion`, `chromatic_aberration`, `defringe_purple`, `vertical`, `horizontal`, `auto_crop`), `offset` (`offset_x`, `offset_y`, `wrap_mode: "wrap_around"|"repeat_edge"|"transparent"`).
- **Composite & Matte:** `photo_mask` (`mode: "linear_gradient"|"radial_gradient"|"luminosity_range"|"color_range"`, `invert` — wire directly into any photo node's mask-capable `strength` socket; `linear_gradient` ramps `1.0` at `start` → `0.0` at `end`, so set `invert: true` to ramp `0.0` → `1.0`), `scopes` (pass-through monitor: `"histogram"|"waveform"|"parade"|"vectorscope"`). `inspect --full` reports header-parsed `native_width`/`native_height` on `image` and `animated_image` objects.

### Reroute Wire Hub (`reroute` + `dissolve_reroute`)

- `kind: "reroute"` (category `utilities`, aliases `"junction"` / `"hub"`) — compact auto-typed pass-through hub with `input` and `output` sockets (`SocketType::Any` until wired; automatically inherits upstream or downstream type constraints, including `Image` + mask sockets and tagged `Handle` sockets). Swap its single `input` wire to redirect all downstream connections without rewiring every consumer.
- `place_node_on_wire` can splice a `reroute` onto an existing wire, `{ "cmd": "bundle_wires_with_reroute", "from_key": "$src", "from_socket": "image", "targets": [...], "name": "Bus", "x": 120, "y": 40, "as": "hub" }` bundles outgoing wires from one output socket through a new reroute hub, and `{ "cmd": "dissolve_reroute", "key": "$hub" }` removes the hub while reconnecting its incoming wire directly to every outgoing target in one undo step.

### Custom Nodes: `model_file` Params & Typed `Handle` Sockets (`add_custom_node`)

- `CustomParamKind::ModelFile` serializes as `{ "type": "model_file", "category": "<ocr|checkpoints|diffusion_models|vae|loras|upscale|vlm|embeddings|custom>", "extensions": ["safetensors", "onnx"], "source_url": "https://...", "example_files": ["model.safetensors"], "hint": "..." }` inside `custom.param_defs`, letting custom/plugin nodes bind local weights discovered by `duckx-cli models` and expose optional manual-download guide metadata (shown via the node's `info-circle` popover in Desktop; `source_url`, `example_files`, and `hint` are optional).
- `SocketType::Handle` sockets inside `custom.sockets` serialize as `{ "key": "model", "ty": "handle", "dir": "in"|"out", "handle_tag": "MODEL" }` with an optional normalized uppercase `handle_tag` (e.g. `"MODEL"`, `"CLIP"`, `"VAE"`, `"CONDITIONING"`, `"LATENT"`, `"CONTROL_NET"`, `"OCR_ENGINE"`). `connect_by_keys` enforces matching tags when both endpoints specify one (and propagates tags through `reroute` hubs); `sockets --json` reports `handle_tag`.

### Color & Color Ramp nodes (`color`, `color_ramp`)

- `kind: "color"` outputs a solid color or linear gradient (`"is_gradient": true`, `"gradient": { "angle": 180.0, "stops": [...] }`). It outputs a normalized RGBA `color` (`0.0..=1.0`) and an RGBA `image` that automatically matches the target canvas size in `blending_effect` / `mix` (defaults to `512×512` standalone).
- `kind: "color_ramp"` maps a scalar or image luminance input on `factor` (mask socket) through up to 32 normalized gradient `stops` (`{ "position", "r", "g", "b", "a" }`). Supports Blender-compatible `color_mode` (`"rgb" | "hsv" | "hsl"`), `interpolation` (`"linear" | "ease" | "cardinal" | "b_spline" | "constant"`), and `hue_interpolation` (`"near" | "far" | "clockwise" | "counter_clockwise"`). Outputs `image` (RGBA), `color` (Color), and `alpha` (grayscale Image).

```json
[
  { "cmd": "add_node", "name": "Noise", "kind": "noise", "params": { "width": 128, "height": 128, "seed": 3 }, "as": "n" },
  {
    "cmd": "add_node",
    "name": "Ramp",
    "kind": "color_ramp",
    "params": {
      "color_mode": "hsv",
      "hue_interpolation": "near",
      "factor": 0.5,
      "stops": [
        { "position": 0.0, "r": 0.1, "g": 0.0, "b": 0.4, "a": 1.0 },
        { "position": 1.0, "r": 1.0, "g": 0.8, "b": 0.2, "a": 1.0 }
      ]
    },
    "as": "ramp"
  },
  { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
  { "cmd": "connect_by_keys", "from_key": "$n", "from_socket": "image", "to_key": "$ramp", "to_socket": "factor" },
  { "cmd": "connect_by_keys", "from_key": "$ramp", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
]
```

### Noise node

`kind: "noise"` writes a procedural image. With no image wired, `width` and `height` are the bitmap. A wired `image` sets that size. A non-zero `warp_strength` warps the field from that image. `render_node` evaluates the `image_output` sink.

- Supported `kind` values: `"perlin"`, `"simplex"`, `"value"`, `"worley"`, `"clouds"`, `"marble"`, `"wood"`, `"grunge"`, `"white"` (uncorrelated uniform white noise), `"gaussian"` (centered Gaussian noise, `±3σ`), `"film_grain"` (variance-preserving Gaussian halide grain with multi-octave quadrature normalization).
- Supported `color_mode` values: `"grayscale"` (monochrome), `"rgb"` (independent 3-channel seeded RGB across any `kind`), `"color_ramp"` (2-stop `color_a`..`color_b`), `"cell_color"` (Worley/Grunge cells).

```json
[
  { "cmd": "add_node", "name": "Grain", "kind": "noise", "params": { "width": 256, "height": 256, "seed": 7, "scale": 4.0, "kind": "perlin", "color_mode": "grayscale" }, "as": "noise" },
  { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
  { "cmd": "connect_by_keys", "from_key": "$noise", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
]
```

```bash
duckx-cli render-node board.duckx --sink Out --out noise.png
```

### Tile node

`kind: "tile"` repeats an input image in a `columns × rows` grid. `size_mode: "expand"` (default) multiplies the input dimensions (e.g. `128×128` → `5×5` = `640×640`, capped at `16384px` per edge); `size_mode: "keep_size"` fits all tiles inside the original dimensions. Supports `mirror_x` / `mirror_y` (flip odd columns/rows) and `offset_x` / `offset_y` (`-1.0..=1.0` brick/stagger shifts). `columns`, `rows`, `offset_x`, and `offset_y` also accept Number socket wires.

```json
[
  { "cmd": "add_node", "name": "Grain", "kind": "noise", "params": { "width": 128, "height": 128, "tileable": true, "seed": 7, "scale": 4.0 }, "as": "noise" },
  { "cmd": "add_node", "name": "Tile", "kind": "tile", "params": { "size_mode": "expand", "columns": 5, "rows": 5, "mirror_x": false, "mirror_y": false, "offset_x": 0.0, "offset_y": 0.0 }, "as": "tile" },
  { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
  { "cmd": "connect_by_keys", "from_key": "$noise", "from_socket": "image", "to_key": "$tile", "to_socket": "image" },
  { "cmd": "connect_by_keys", "from_key": "$tile", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
]
```

```bash
duckx-cli render-node board.duckx --sink Out --out tiled.png
```

## Image to ASCII Node & Ascii Artboard Wiring

- Node kind: `image_to_ascii` (`add_node` with `"kind": "image_to_ascii"`).
  - Inputs: `image` (RGBA), `width` (cols), `brightness` (`-1..1`), `contrast` (`-1..1`), `threshold` (`0..1`).
  - Outputs: `text` (drives `ascii_artboard`, `text`, `markdown`, `code_block`), `width`, `height`.
- `ascii_artboard` sockets: input `text`; outputs `text`, `width`, `height`.
- Headless evaluation: `duckx-cli render-node board.duckx --sink <image_to_ascii_key_or_name> --out ascii.txt --json` (returns `{ ok, sink, kind: "image_to_ascii", width, height, text, out }`).

### Math & Normal-Map Nodes (`math`, `vector_math`, `map_range`, `clamp`)

- `kind: "math"` supports 41 Blender-style ops (`op`, `a`, `b`, `c`, `clamp`). Its inputs accept either `Number` wires or `Image` wires (evaluated per RGB channel with optional `0..1` clamping).
- `kind: "vector_math"` supports 27 3D vector ops (`add`, `sub`, `mul`, `div`, `multiply_add`, `scale`, `cross_product`, `dot_product`, `project`, `reflect`, `refract`, `faceforward`, `distance`, `length`, `normalize`, `absolute`, `minimum`, `maximum`, `floor`, `ceil`, `fract`, `modulo`, `wrap`, `snap`, `sine`, `cosine`, `tangent`). Inputs (`vec_a`, `vec_b`, `vec_c`) accept either `Vec2` wires or `Image` wires (per-pixel RGB); vector ops output both `vector` (`Vec2`) and `image` (`Image`), while scalar ops (`dot_product`, `length`, `distance`) output `result` (`Number`) and `image` (`Image`). Set `"space": "signed"` (vs `"unit"`, default) to decode 8-bit image channels `[0..255]` → `[-1..1]` and pack vector results back to `[0..255]`.
- `kind: "map_range"` remaps scalars or images (`interpolation: "linear" | "stepped" | "smoothstep" | "smootherstep"`, `clamp`, `value`, `from_min`, `from_max`, `to_min`, `to_max`, `steps`).
- `kind: "clamp"` constrains scalars or images (`mode: "min_max" | "range"`, `value`, `min`, `max`).

```json
[
  { "cmd": "add_node", "name": "FlatNormal", "kind": "color", "params": { "r": 0.5, "g": 0.5, "b": 1.0, "a": 1.0 }, "as": "nrm" },
  { "cmd": "add_node", "name": "LightDot", "kind": "vector_math", "params": { "op": "dot_product", "space": "signed", "b": [0.0, 0.0, 1.0] }, "as": "dot" },
  { "cmd": "add_node", "name": "Remap", "kind": "map_range", "params": { "interpolation": "smoothstep", "from_min": 0.2, "from_max": 0.9, "to_min": 0.0, "to_max": 1.0 }, "as": "mr" },
  { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
  { "cmd": "connect_by_keys", "from_key": "$nrm", "from_socket": "image", "to_key": "$dot", "to_socket": "vec_a" },
  { "cmd": "connect_by_keys", "from_key": "$dot", "from_socket": "image", "to_key": "$mr", "to_socket": "value" },
  { "cmd": "connect_by_keys", "from_key": "$mr", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
]
```

### Multi-Layer Compositing (`blending_effect` / "Layers")

- `kind: "blending_effect"` (UI title `"Layers"`) composites up to 8 bottom-to-top layers (`layers: [{ name, mode, opacity, visible, collapsed }, ...]`). The bottom-most visible layer acts as the base canvas and defines output dimensions.
- Layer 0 (bottom/Base) binds to `image_a` / `opacity_0`; layer 1 binds to `image_b` / `opacity`; layers `2..7` bind to `layer_2..layer_7` / `opacity_2..opacity_7`.
- Supported `mode` values (31 total across 7 groups; tolerant alias parsing also accepts labels/PascalCase/compact keys and `"add"` / `"plus"` -> `"linear_dodge"`):
  - **Normal:** `normal`, `dissolve`
  - **Darken:** `darken`, `multiply`, `color_burn`, `linear_burn`, `darker_color`
  - **Lighten:** `lighten`, `screen`, `color_dodge`, `linear_dodge`, `lighter_color`
  - **Contrast:** `overlay`, `soft_light`, `hard_light`, `vivid_light`, `linear_light`, `pin_light`, `hard_mix`
  - **Comparative:** `difference`, `exclusion`, `subtract`, `divide`
  - **Component:** `hue`, `saturation`, `color`, `luminosity`
  - **Extra:** `reflect`, `glow`, `negation`, `xor`
- Use `reorder_blend_layer` (`{ key, from_index, to_index }`) and `remove_blend_layer` (`{ key, index }`) to reorder or remove layers while automatically shifting connected image and opacity/mask wires.

### Vector Path Gradients, Stroke & Point Operations (`fill`/`stroke` `Paint`, `stroke_align`, `outline_stroke`, `merge_path_points`, `align_path_points`, `distribute_path_points`)

- `add_path`, `add_rect`, `add_ellipse`, `add_polygon`, `add_object` (`kind: "path"`), and `patch_object` accept a `Paint` JSON value on both `fill` and `stroke`:
  - `add_path` takes an SVG path `d` string (`M/L/C/Q/A/Z`, multiple subpaths, optional `fill_rule`, `x`, `y`) and shifts local bounds to `(0, 0)` while adjusting `translation` so world bounds stay exact (`add_object` with `kind: "path"` does the same origin normalization).
  - `group_by_keys` accepts an optional `"name"` string (defaults to `"Group"`). `make_clipping_mask` accepts an optional `"name"` string (initializes Clip Group bounds from the mask path's tight AABB in the same undo transaction); Clip Groups render properly in both raster PNG/image export and SVG export (`<clipPath>`). Batch failures report `command[i] (<cmd>): <message>`.
  - **Solid:** `{ "r", "g", "b", "a" }` or a CSS hex string (`"#RGB"`, `"#RGBA"`, `"#RRGGBB"`, `"#RRGGBBAA"` — accepted anywhere `Rgba` is deserialized, including gradient stops and freeform points; serialization stays `{ "r", "g", "b", "a" }`).
  - **Linear gradient:** `{ "kind": "linear", "start": [x, y], "end": [x, y], "stops": [{ "offset": 0.0, "color": { "r", "g", "b", "a" } }, ...], "spread"?: "pad" | "reflect" | "repeat", "transform"?: [sx, ky, kx, sy, tx, ty] }`
  - **Radial gradient:** `{ "kind": "radial", "center": [x, y], "radius": r, "focal"?: [x, y], "focal_radius"?: fr, "stops": [...], "spread"?: "pad" | "reflect" | "repeat", "transform"?: [sx, ky, kx, sy, tx, ty] }`
  - **Conic gradient:** `{ "kind": "conic", "center": [x, y], "angle"?: deg, "stops": [...], "spread"?: "pad" | "reflect" | "repeat", "transform"?: [6 floats] }`
  - **Diamond gradient:** `{ "kind": "diamond", "center": [x, y], "radius": r, "angle"?: deg, "stops": [...], "spread"?: "pad" | "reflect" | "repeat", "transform"?: [6 floats] }`
  - **Freeform gradient:** `{ "kind": "freeform", "falloff"?: 2.0, "points": [{ "pos": [x, y], "color": { "r", "g", "b", "a" }, "spread"?: 1.0 }, ...], "transform"?: [6 floats] }` (2–16 points, smooth inverse-distance weighting; `falloff` in `0.5..=6.0` controls blend softness)
- Pure vector illustration `Group`s (2+ direct children containing only `path`/`draw`/`line`/`svg` or nested illustration groups) suppress overlap warnings in `lint`, `spatial`, and `map` (no `!` collision flood on layered illustrations). `inspect`, `observe`, `spatial`, `map`, and `lint` all use exact tight curve bounds (`ParamCurveExtrema`) so curved paths inside a `Group` or `Frame` do not report false `OVERFLOWS`.
- Gradient coordinates live in normalized `[0..1] × [0..1]` local path bbox space. `patch_object` cleanly replaces across all paint variants and preserves unspecified fields when patching within the same variant. `export` renders fill and stroke gradients identically to PNG and SVG (`<linearGradient>` / `<radialGradient>`, or embedded PNG `<pattern>` for conic/diamond/freeform). Inspect formats anytime with `duckx-cli schema --kind path --json`.
- Path payloads (`add_rect`, `add_ellipse`, `add_polygon`, `patch_object`) accept `"stroke_align": "center" | "inner" | "outer"` (serde aliases `"inside"` / `"outside"`). `outline_stroke` expands strokes honoring `stroke_align`, `stroke_miter_limit`, and dash settings; paths with a visible fill keep their fill (stroke cleared) and emit an outlined `"<Name> Stroke"` path immediately above them, while stroke-only paths convert in-place.
- Address anchors with `{ "contour": 0, "anchor": 0 }`.
- `merge_path_points` (`{ key, points }`) welds adjacent anchors, closes an open contour from its endpoints, or joins two open contours at their endpoints.
- `align_path_points` (`{ key, points, kind, key_point? }`) aligns 2+ anchors along `left | center_h | right | top | center_v | bottom` in world space (pinning optional `key_point` stationary); `distribute_path_points` (`{ key, points, kind }`) spaces 3+ anchors evenly (`horizontal | vertical`).

### Diagram Flows (`add_flow` + `flows`)

Flows are smooth connectors drawn above every object. A Flow whose attached target endpoints all reside inside the same Container (`Frame`) may live inside that Container's nested `containers/<slug>_<key>/` folder; cross-boundary Flows stay at the document root. Each end attaches to an object with an `anchor` (`"auto4"` default, `"auto8"`, a side `n|ne|e|se|s|sw|w|nw`, or `"free:u,v"` / `{ "free": [u, v] }` on the edge) and an optional `pointer` `{ u, v, note }` that targets a spot inside the object (for example one button in a screenshot). `{ "point": [x, y] }` leaves an end loose on the canvas.

```json
[
  { "cmd": "add_text", "name": "Login", "text": "Login", "x": 0, "y": 0, "as": "login" },
  { "cmd": "add_image", "name": "Screenshot", "file_path": "shot.png", "x": 360, "y": 0, "as": "shot" },
  { "cmd": "add_flow", "from": { "key": "$login", "anchor": "e" }, "to": { "key": "$shot", "pointer": { "u": 0.32, "v": 0.61, "note": "Submit button" } }, "label": "calls", "as": "f1" },
  { "cmd": "set_flow_end", "key": "$f1", "end": "from", "spec": { "key": "$login", "anchor": "auto8" } }
]
```

- Read relationships without payload data: `duckx-cli flows board.duckx --text` (or MCP `inspect { mode: "flows", text: true }`) prints `flow k_f1 "calls": k_login "Login" (text) .E --> k_shot "Screenshot" (image) .W @(0.32,0.61) "Submit button"`. JSON mode returns `{ key, label, direction, from, to }` where each end is `{ key, name, kind, anchor, side, pointer? }` or `{ point }`. `inspect` summaries also include a `flows` array.
- Style with `add_flow.style` or `patch_object` on the flow's `style` object (`stroke`, `stroke_width`, `stroke_dashed`, `stroke_dash_length`, `stroke_dash_gap`, `arrow_size_ratio`). `direction` (`"forward" | "backward" | "both" | "none"`) and `label` live at top-level of flow `data` (and as top-level options on `add_flow`). `patch_object` replaces `start` / `end` wholesale.
- Deleting a target leaves that end loose at its last position; `lint` reports `FLOW_DETACHED`. Add a `note` to every pointer to avoid `FLOW_POINTER_UNLABELED`.

### Custom WGSL Shader & Wasm Filter Runtime (`duckx-render`)

- `duckx_render::wgsl_shader::{validate_wgsl_shader, eval_wgsl_shader, DEFAULT_WGSL_SHADER_CODE}` (feature `gpu-shader`, default on): Naga-validated `wgpu` compute shader ABI (`input_a`, `input_b`, `output`, `uniforms`).
- `duckx_render::wasm_plugin::eval_wasm_filter` (feature `wasm-plugins`, default on): fuel-metered, pure-compute `wasmi` linear-memory sandbox (`memory`, optional `alloc`, `process_rgba(ptr, w, h, p0, p1, p2, p3) -> i32`).

### Comic Grid Per-Panel Fill (`set_comic_panel_fill`)

- `set_comic_panel_fill` (`{ key, leaf_id, fill? }`) sets an independent RGBA fill color (`{ r, g, b, a }`) on a single `comic_grid` panel leaf, or clears the override back to `comic_grid.fill` when `fill` is `null` or omitted.
- `comic_grid` JSON payloads also accept an optional `fill` object on each `root` leaf node (`{ "type": "leaf", "id": ..., "fill": { "r", "g", "b", "a" } }`).

### Color Palette Card (`kind: "color_palette"`)

- Create with `add_object` (`kind: "color_palette"` or alias `"palette"`, optional `data: { "title": "...", "swatches": [{ "id": 1, "name": "...", "color": { "r", "g", "b", "a" } }] }`) and update via `patch_object`. Dimensions auto-fit the swatch count (`supports_resize() == false`). Inspect schema anytime with `duckx-cli schema --kind color_palette --json`.