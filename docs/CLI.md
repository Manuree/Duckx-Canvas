# Duckx Canvas — CLI & MCP Server Guide (`duckx-cli`)

> Looking for the desktop application guide? See the **[Desktop (GUI) User Guide](GUI.md)**.

`duckx-cli` is the headless command-line tool and stdio Model Context Protocol (MCP) server for **Duckx Canvas**. It creates, inspects, queries, lints, edits, lays out, rasterizes, exports, and evaluates `.duckx` v3 packages (and still opens v2 files) and image-processing node graphs directly via `duckx-core`, `duckx-render`, and `duckx-services` with zero GPU window or GUI dependency. Saving writes v3. Opening a damaged package recovers what it can and returns a `recovery` report from `inspect --json` and MCP `document.open`; Save writes the repaired v3 package and keeps raw damaged data under `recovery/`.

---

## Table of Contents

- [1. Installation & Cargo Features](#1-installation--cargo-features)
- [2. Global Flags, Sandboxing & Exit Codes](#2-global-flags-sandboxing--exit-codes)
- [3. CLI Subcommands Reference](#3-cli-subcommands-reference)
- [4. JSON Command Batches (`exec`)](#4-json-command-batches-exec)
- [5. Lint Rules](#5-lint-rules)
- [6. MCP Server (`duckx-cli mcp`)](#6-mcp-server-duckx-cli-mcp)
- [7. End-to-End Recipes](#7-end-to-end-recipes)

---

## 1. Installation & Cargo Features

### Windows Release Package

Running the standard Windows installer (`install.ps1`) places `duckx-cli.exe`, `duckx-canvas.exe`, `assets/`, `built-in-plugins/`, and the license/notice files (`LICENSE`, `THIRD_PARTY_NOTICES.md`, `THIRD_PARTY_LICENSES.md`) in `%USERPROFILE%\.duckx-canvas\bin` and adds that folder to your User `PATH`.

If you only want `duckx-cli.exe` (downloads the lightweight `duckx-cli-windows-x64.zip` package + `.sha256`, including the license/notice files), pass `-CliOnly` — and optionally `-Version vX.Y.Z`:

```powershell
# Lightweight CLI-only install
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Manuree/Duckx-Canvas/main/install.ps1))) -CliOnly

# Pin a specific release version
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Manuree/Duckx-Canvas/main/install.ps1))) -CliOnly -Version v0.6.0
```

### Build from Source

**Prerequisites:** Rust 1.100+.

```bash
# Full build (includes render and ocr features by default)
cargo build -p duckx-cli --release

# Minimal core-only build (no raster rendering or OCR dependencies)
cargo build -p duckx-cli --no-default-features --release
```

### Cargo Feature Matrix

| Feature | Default | Enables |
|---|---|---|
| `render` | Yes | `export`, `render-node`, `image` (`flip`/`crop`), `exec --render`, `exec --sync-metrics`, and MCP `export`, `render_node`, `exec.preview`, `exec.sync_metrics` |
| `ocr` | Yes | `ocr` subcommand (built-in offline ONNX OCR via `rten`: `openthaiv2` Thai+English & `ppocrv6` 50 languages, plus optional legacy `ocrs` engine), plus `plugins` and `models` commands |
| `--no-default-features` | — | Pure `duckx-core` build: `init`, `inspect`, `spatial`, `map`, `flows`, `get`, `query`, `lint`, `sockets`, `schema`, `exec`, `live`, and MCP `document`, `exec`, `inspect`, `tx`. Calling gated commands returns `unsupported_feature` (exit code `1`). |

---

## 2. Global Flags, Sandboxing & Exit Codes

### `--json` Structured Output

Most subcommands accept `--json` for machine-readable output (`schema` and `exec` always output JSON and accept `--json` as a no-op). When `--json` is present on any invocation, errors are emitted on **stderr** in structured JSON:

```json
{
  "ok": false,
  "error": {
    "code": "lint",
    "message": "lint check failed with 1 finding(s)"
  }
}
```

Without `--json`, errors are printed to **stderr** as `error: <message>`.

### Filesystem Sandbox (`--allow-dir` / `--no-fs`)

Control host filesystem access during untrusted batch execution or AI agent sessions:

- **Default:** Unrestricted filesystem access.
- **`--allow-dir <dir>`:** Canonicalizes paths and restricts reads/writes inside `<dir>` (rejecting path traversal or symlink escapes). Supported on `exec`, `export`, and `mcp`.
- **`--no-fs`:** Disables host filesystem reads/writes inside commands (`add_image`/`add_svg`/`replace_image` `file_path` and all MCP file operations). Mutually exclusive with `--allow-dir`. Supported on `exec` and `mcp`.

### Semantic Exit Codes

| Exit Code | Error `code` | Meaning |
|---:|---|---|
| `0` | — | Success |
| `1` | `io`, `not_found`, `exists`, `exec`, `render`, `ocr`, `unsupported_feature` | Runtime, I/O, missing/existing target, command execution, render/OCR failure, or disabled Cargo feature |
| `2` | `usage`, `parse` | Invalid CLI arguments/flags or invalid JSON / `.duckx` parse failure |
| `3` | `lint` | `--strict` lint check failed (`lint --strict` or `exec --strict`) |
| `4` | `sandbox` | Filesystem sandbox violation (`--no-fs` or path escaped `--allow-dir`) |
| `5` | `recovery` | Package recovery or newer `app_version` safety refusal (pass `--allow-recovery` only after inspecting) |

---

## 3. CLI Subcommands Reference

Run `duckx-cli --help` (or `-h` / `help`) for built-in usage text.

### `init` — Create a Blank `.duckx` v3 Package

```bash
duckx-cli init <file.duckx> [--force | -f] [--json]
```

Creates an empty `.duckx` v3 archive. Fails with `exists` (exit `1`) if `<file.duckx>` already exists unless `--force` (`-f`) is passed. Opening a v2 file loads it without rewriting; the next save writes v3.

### `inspect` — Summarize Document Contents

```bash
duckx-cli inspect [<file.duckx>[/<object>]] [--full] [--sockets] [--text] [--live] [--live-target|--target|-t <id|file>] [--json]
```

Reports object counts, nodes, wire connections, embedded assets, document metadata, and stack-ordered objects (`key`, `name`, `kind`, `parent_key`, `z_index`, `transform`, `bounds`, `meta`, `sockets`). Bounding boxes use exact tight curve bounds (`ParamCurveExtrema`) for vector paths and union of descendants for groups, matching `observe`, `spatial`, `map`, and `lint`. Pass `--full` to include each object's serialized payload `data` (plus header-parsed `native_width` and `native_height` on `image` and `animated_image` objects), `--sockets` to include socket lists on plain non-node objects, `--text` for compact non-vision spatial lines (signed parent margins `T,R,B,L`, `off_view`, snippets, and flows), or `--live` / `--live-target` (`--target` / `-t`) to read directly from a running desktop window (`<file.duckx>` is optional when `--live` is used).

### `spatial` — 2D Spatial Relation & Occlusion Graph

```bash
duckx-cli spatial [<file.duckx>[/<object>]] [--text | --json] [--live] [--live-target|--target|-t <id|file>]
```

Analyzes 2D layout relationships without screenshots (defaults to compact plain text; pass `--json` for structured data):

- **Containment & Margins:** `INSIDE` / `OVERFLOWS` with signed edges `T,R,B,L` (negative values report exact overhang in world units), using exact tight curve bounds so cubic Bezier paths inside a `Group` or `Frame` do not trigger false overflows.
- **Z-Order Occlusion:** Detects `OCCLUDES_TEXT` (non-text object stacked in front of a `Text` object) and `OVERLAPS` with overlap dimensions and coverage percentage. Intentional label overlays (`Text`/`Svg` drawn in front of an enclosing `Path`/`Image`), clip groups, and pure vector illustration `Group`s (`Path`/`Draw`/`Line`/`Svg` or nested illustration groups with 2+ children) are exempted, matching `lint`.
- **Sparse Directional Neighbors:** Reports the nearest `RIGHT_OF` and `BELOW` sibling with exact `gap` / `TOUCHING` and edge alignment (`top=0`, `mid_y=0`, `bot=0`, `left=0`, `mid_x=0`, `right=0`, or `dy_top`/`dx_left`).

### `map` — Semantic ASCII Spatial Map

```bash
duckx-cli map [<file.duckx>[/<object>]] [--width <cols>] [--height <rows>] [--in-rect x,y,w,h] [--live] [--live-target|--target|-t <id|file>]
```

Projects canvas bounding boxes (exact tight curve bounds) in back-to-front stack order onto a compact ASCII grid (default `56×20`, clamped to `20..=120` × `8..=60`) with:

- World-bounds header and cell scale (`1 cell ≈ WxH px`).
- Kind-prefixed tags (`F` Frame, `G` Group, `T` Text, `P` Path/Line/Draw, `I` Image/SVG, `N` Node, `C` Card/Other).
- Explicit `!` collision markers and an `overlaps:` line for real leaf overlaps (ignoring intentional labels inside enclosing `Path`/`Image`, clip groups, and pure vector illustration `Group`s).
- A `legend:` mapping each tag to its object `key`, name, kind, world bounds, and `off_view` flag when attached live.

### `flows` — List Diagram Flow Relationships

```bash
duckx-cli flows [<file.duckx>[/<object>]] [--ref <selector>] [--text] [--live] [--live-target|--target|-t <id|file>]
```

Lists flow connectors (`key`, `label`, `direction`, `from`, `to`) without dumping full payload JSON. Pass `--ref <selector>` (or `<file.duckx>/<object>`) to scope to flows touching that subtree, `--text` for one compact line per edge, or `--live` / `--live-target` (`--target` / `-t`) to query a running desktop window.

### `live` — Inspect or Control Running Desktop Windows

```bash
duckx-cli live <list|ping|context|flush|undo|redo|checkpoint|rollback|list-checkpoints|save> [...] [--target|--live-target|-t <id|file>] [--text] [--json]
```

Discovers and communicates with running Duckx Canvas desktop windows over the authenticated loopback Live AI Bridge (`127.0.0.1`):

- `list`: list reachable desktop instances (`instance_id`, `pid`, `addr`, `title`, `file_path`).
- `ping` / `context` / `flush`: check liveness, inspect viewport/selection/tool/mode (pass `--text` for compact output), or skip remaining cursor playback animation.
- `undo` / `redo`: step undo/redo history on the live window.
- `checkpoint <tag>` / `rollback <tag>` / `list-checkpoints`: create, restore, or list named live snapshots.
- `save [<path.duckx>]` (or `--out <path.duckx>`): save the live document (requires a path when the window is unsaved `Untitled`).

### `get` — Fetch Specific Objects

```bash
duckx-cli get [<file.duckx>[/<object>]] (--ref <selector> | --keys <k1,k2> | --names <n1,n2> | <key-or-name>...) [--tree] [--sockets] [--text] [--live] [--live-target <id|file>] [--json]
```

Returns full object details (always including payload `data`) for every matching selector. Singular `--key` and `--name`, `--ref`, comma-separated lists, and positional selectors (matched by key first, then name) are supported and deduplicated. Pass `--tree` to include descendants, `--sockets` to include socket lists on non-node objects, `--text` for compact lines, or `--live` / `--live-target` to read from a running desktop window (`<file.duckx>` is optional with `--live`). Fails with `not_found` if any selector misses.

### `query` — Filter Objects by Kind, Name, Parent, or Bounds

```bash
duckx-cli query [<file.duckx>] [--kind <k>] [--name <substr>] [--parent <key|root|none>] [--in-rect <x,y,w,h>] [--full] [--sockets] [--text] [--live] [--live-target <id|file>] [--json]
```

- `--kind <k>`: matches exact kind, aliases (`code` → `code_block`, `todo` → `todo_list`, `rect`/`rectangle` → `path`), `"node"` (all `node:*`), or a bare node kind (e.g. `levels` matches `node:levels`).
- `--name <substr>`: case-insensitive substring match.
- `--parent <key|root|none>`: filters by parent key, or top-level objects when `root` or `none`.
- `--in-rect x,y,w,h`: spatial bounding-box intersection (`w >= 0`, `h >= 0`).
- `--full` / `--sockets` / `--text`: include payload `data`, socket lists, or emit compact non-vision lines.
- `--live` / `--live-target <id|file>`: query a running desktop window directly (`<file.duckx>` is optional).

### `lint` — Validate Layout, Assets & Node Sinks

```bash
duckx-cli lint [<file.duckx>] [--strict] [--no-overlap] [--no-overflow] [--no-text-overflow] [--no-contrast] [--no-flow-crossing] [--live] [--live-target <id|file>] [--json]
```

- `--no-overlap`: disables `SIBLING_OVERLAP` and `OCCLUDED_TEXT`.
- `--no-overflow`: disables `OVERFLOW_FRAME`.
- `--no-text-overflow`: disables `TEXT_OVERFLOW`.
- `--no-contrast`: disables `LOW_CONTRAST`.
- `--no-flow-crossing`: disables `FLOW_CROSSES_OBJECT`.
- `--strict`: exits with code `3` if **any** finding (error or warning) is reported (works in both headless and `--live` modes).
- `--live` / `--live-target <id|file>`: lint the document currently open in a running desktop window (`<file.duckx>` is optional).
- Clean plain-text output prints `OK lint: 0 findings`.

### `sockets` — Inspect Input/Output Sockets

```bash
duckx-cli sockets <file.duckx> (--key <key> | --name <name>) [--json]
duckx-cli sockets --kind <kind> [--json]
duckx-cli sockets --live (--ref <selector> | --key <key> | --name <name>) [--live-target|--target|-t <id|file>] [--json]
```

Lists each socket's `key`, `ty` (type), `dir` (`in`/`out`), `multi` (accepts multiple wires), and `mask`. Mutually exclusive between targeting an object in a `.duckx` file, targeting a live desktop window object (`--live` with `--ref`, `--key`, or `--name`), or querying a canonical kind / `node:<kind>` / bare node kind via `--kind`.

### `schema` — Inspect Command, Payload & Node Schemas

```bash
duckx-cli schema [--kind <kind> | --cmd <name> | <kind>] [--json]
```

Always prints pretty JSON (the live source of truth for the full catalog):

- Without flags: outputs `payload_kinds` (21 kinds), `batch_ref_syntax`, `commands` (66 commands), and `nodes` (55 built-in nodes with default parameters and sockets).
- With `--kind <kind>` (or positional `<kind>`): outputs `{ kind, default_data, sockets }` (plus `paint_formats` for `path`, and `notes` for `node:photo_mask` documenting `linear_gradient` polarity where `start` → `end` ramps `1.0` → `0.0` and `invert: true` flips to `0.0` → `1.0`) for that payload kind or node kind (accepts `node:<kind>`, bare node kind, or payload kind).
- With `--cmd <name>`: outputs summary, required fields, and optional fields for a single batch command (e.g. `duckx-cli schema --cmd add_path --json`).

### `exec` — Execute a JSON Command Batch

```bash
duckx-cli exec [<file.duckx>] (--commands <path|inline|-> | --commands-json <json>) [--out <out.duckx>] [--create] [--dry-run] [--atomic] [--sync-metrics] [--critique] [--strict] [--text] [--render <path>] [--render-bg <hex|transparent>] [--render-padding <f32>] [--render-scale <f32>] [--allow-recovery] [--live] [--live-target|--target|-t <id|file>] [--agent <name>] [--color <hex|name>] [--label <text>] [--instant] [--no-fs | --allow-dir <dir>] [--json]
```

Short flags: `-c` (`--commands`), `-o` (`--out`), `-t` (`--live-target` / `--target`).

- `--commands <path|inline|->`: path to a JSON file, `-` to read from stdin, or an inline JSON array `[...]` / object `{...}`.
- `--commands-json <json>`: inline JSON command object or array (mutually exclusive with `--commands`).
- `--out <out.duckx>`: destination file (defaults to overwriting `<file.duckx>` in-place).
- `--create`: starts with a blank document if `<file.duckx>` does not yet exist.
- `--dry-run`: runs commands (and optional lint) without writing the `.duckx` file.
- `--atomic`: wraps the batch in a single undo transaction and rolls back cleanly if any command fails.
- `--sync-metrics` *(requires `render`)*: re-measures ASCII artboard text metrics using bundled fonts.
- `--critique`: runs `lint` after executing commands and includes `"lint"`, `"observation"` (compact delta), `"aliases"` (when `"as"` bindings were used), and optional `"critique"` (only when errors/warnings exist) in the JSON response.
- `--strict`: runs `lint` and aborts/rolls back (exit code `3`) if any finding exists (also works with `--live`).
- `--text`: prints compact delta `observation` (`+`/`~`/`-`, `unchanged(N)`, signed parent margins `T,R,B,L`) plus zero-token-when-clean `critique` lines instead of JSON.
- `--render <path>` *(requires `render`)*: rasterizes/exports the resulting document to `png`, `jpg`/`jpeg`, `webp`, `bmp`, `tga`, `qoi`, `tif`/`tiff`, or `svg` (works in both headless and `--live` modes via `LiveRequest::Export`). Returns `render: { out, width, height, bytes }` in both modes (live also retains `rendered: "<path>"`). Tune with `--render-bg`, `--render-padding`, and `--render-scale`.
- `--allow-recovery`: explicitly allow overwriting a package opened with recovery abnormalities or a newer `app_version`.
- `--live` / `--live-target` (`--target` / `-t` `<id|file>`): dispatches the batch straight to a running Duckx Canvas window (`<file.duckx>` is optional, including for unsaved `Untitled` windows) with optional AI cursor badge `--label`, `--agent`, `--color`, and `--instant` (skips staged playback animation). Always returns `observation`, `created_bounds` (tight curve bounds), and `aliases` (when bound).
- When neither `--text`, `--critique`, `--strict`, nor `--render` is passed in headless mode, `exec` returns the legacy bare JSON array of command results for backward compatibility.

### `image` — Flip, Crop, or Extract Frames from Image Objects *(requires `render`)*

```bash
duckx-cli image flip <file.duckx> --key <key> --axis <horizontal|h|vertical|v> [--out|-o <out.duckx>] [--json]
duckx-cli image crop <file.duckx> --key <key> --rect <x1,y1,x2,y2> [--in-place] [--out|-o <out.duckx>] [--json]
duckx-cli image extract-frame <file.duckx> --key <anim-key> [--frame <idx>] [--out|-o <out.duckx>] [--json]
```

- `image flip`: flips the image asset bytes in-place on the targeted object.
- `image crop`: crops the pixel rectangle `(x1, y1)` to `(x2, y2)`. By default inserts a new `<name>-crop` image 24 world units to the right of the source; pass `--in-place` to replace the source image instead.
- `image extract-frame`: extracts a single frame from an `animated_image` object as a static image.

### `import` — Import External Formats via Importer Plugins *(requires `plugins`)*

```bash
duckx-cli import <file.duckx> --from <input-file> [--out <out.duckx>] [--params <json>] [--plugins-dir <dir>] [--no-fs | --allow-dir <dir>] [--json]
```

Imports an external file using a registered `duckx.Importer` plugin into `<file.duckx>` (or `--out`).

### `share` — Encode, Decode & Import Node Share Codes

```bash
duckx-cli share encode <file.duckx> [--keys k1,k2 | --all] [--keep-local-paths] [--json]
duckx-cli share decode <code> [--json]
duckx-cli share import <file.duckx> <code> [--x <f32>] [--y <f32>] [--out <out.duckx>] [--create] [--json]
```

### `models`, `plugins` & `presets` *(feature-gated)*

```bash
duckx-cli models [--category <ocr|checkpoints|diffusion_models|vae|loras|upscale|vlm|embeddings|custom>] [--root <dir>] [--json]
duckx-cli plugins <list|install|enable|disable|remove|check|run|run-script|check-builtin|update-builtin|runtime|setup-venv|install-deps> [...] [--json]
duckx-cli presets <list|save|apply|remove> [...] [--json]
```

### `export` — Rasterize or Export Canvas, Selection, or Frame *(requires `render`)*

```bash
duckx-cli export [<file.duckx>[/<object>]] --out|-o <path> [--out|-o <path2>...] [--ref <selector>] [--keys <k1,k2> | --frame <key-or-name>] [--scale <f32>] [--padding <f32>] [--bg <hex|transparent|none>] [--live] [--live-target <id|file>] [--allow-dir <dir>] [--json]
```

- Supported formats (by file extension): `png`, `jpg`/`jpeg`, `webp`, `bmp`, `tga`, `qoi`, `tif`/`tiff`, and `svg`. Pass `--out` (`-o`) multiple times to write several formats in one run.
- `--ref` (or inline `<file.duckx>/<object>`), `--frame` (Frame key or name), and `--keys` (comma-separated object keys) are mutually exclusive; omitting all exports the entire canvas.
- `--live` / `--live-target <id|file>`: exports directly from a running desktop window via `LiveRequest::Export` (`<file.duckx>` is optional). Live raster exports snapshot on the UI thread and rasterize/encode on a background thread so the desktop UI stays responsive.
- Clip Groups are supported in both raster export (`png`/`jpg`/`webp`/`bmp`/`tga`/`qoi`/`tiff`, using offscreen masked compositing for all child payloads) and SVG export (`<clipPath>` in `<defs>` + `<g clip-path="url(#...)">`).
- `--padding`: extra margin around bounds (`>= 0`, default `0.0`).
- `--bg`: background color (`#RGB`, `#RRGGBB`, `#RRGGBBAA`, `transparent`, or `none`; defaults to transparent).

### `render-node` — Evaluate & Export an `image_output` Sink *(requires `render`)*

```bash
duckx-cli render-node [<file.duckx>] [--sink <key-or-name>] --out|-o <path> [--format|-f <fmt>] [--max-edge <px>] [--plugins-dir <dir>] [--models-dir <dir>] [--live] [--live-target|--target|-t <id|file>] [--json]
```

Evaluates the node graph into an `image_output` sink node (defaults to the first `image_output` node in stack order if `--sink` is omitted; `--sink` accepts object keys, names, or `ref` selectors).

- `--live` / `--live-target` (`--target` / `-t`): evaluates directly from a running desktop window (`<file.duckx>` is optional) via `LiveRequest::RenderNode`, running off the UI thread while reusing the desktop decoded image and node cache.
- `--max-edge <px>`: evaluates a fast uniform-scale preview (`EvalResolution::Preview(LongEdge(max_edge))`) where multi-source inputs, `Transform`, `Filters`, `Blank`, `Rasterize`, `ResizeImage`, `Noise`, and `Tile` scale from a single uniform graph pixel scale (omitting `--max-edge` evaluates at `EvalResolution::Full`).
- Supported formats: `png`, `jpeg`/`jpg`, `tiff`/`tif`, `exr`, `webp`, `bmp`, `tga`, `qoi`, `hdr`, `pnm`.
- Format precedence: `--format` flag > `--out` file extension > sink node's configured `output.format` (default `png`).
- `tiff` and `exr` preserve extra custom channels; `jpeg` drops alpha.
- `--plugins-dir` / `--models-dir`: override plugin and model directories for headless evaluation.

### `ocr` — Extract Text from an Image *(requires `ocr`)*

```bash
duckx-cli ocr <image-path> [--engine <auto|openthaiv2|ppocrv6|ocrs|ai>] [--provider <id>] [--model <id>] [--mode <plain|markdown>] [--prompt <text>] [--json]
```

Runs local offline OCR (`openthaiv2` OpenThai 2.2 default for Thai + English, `ppocrv6` PP-OCRv6 Tiny for 50 languages, or legacy `ocrs` for English/Latin) or AI Vision OCR on `<image-path>` and prints extracted text (or JSON with `ok`, `engine`, `provider_id`, `model`, `text`).

### `mcp` — Start the Stdio MCP Server

```bash
duckx-cli mcp [--file|-f <file.duckx> | <file.duckx>] [--attach [<auto|id|file>]] [--profile <full|compact>] [--no-images] [--log <path.jsonl>] [--no-fs | --allow-dir <dir>]
```

Starts the line-delimited JSON-RPC 2.0 MCP server on stdin/stdout. See [Section 6](#6-mcp-server-duckx-cli-mcp) for details.

---

## 4. JSON Command Batches (`exec`)

Commands are internally tagged JSON objects using `"cmd": "<snake_case>"`.

### Batch Aliases (`"as"`, `"$alias"`) & Object `ref` Selectors

Any creation/split command that returns `object_created` or `objects_created` accepts `"as": "alias_name"`. Later commands in the same batch can reference:

- `"$alias_name"` — resolves to the created key (or the first key for multi-object commands).
- `"$alias_name[0]"`, `"$alias_name[1]"`, … — resolves to indexed keys from multi-object commands (`duplicate_by_keys`, `ungroup_by_key`, `pathfinder`, `release_compound_path`).

When `"as"` bindings are used, `exec` returns them in `"aliases"` (a JSON object mapping each alias to a key string or array of keys) in live mode, MCP mode, and headless mode (`--critique`, `--strict`, or `--render`).

Commands that take an existing object key (`patch_object`, `move_by_key`, `set_parents`, `rename_by_key`, etc.) also accept unique `ref` selectors when the value does not start with `$`:

- `"Parent/Child"` — exact hierarchy path (each segment matches name or key).
- `"Name"` — unique object name (fails with an `ambiguous` error if multiple objects share the name).
- `"Name#key"` — explicit disambiguated selector.

Batch failures report `command[<i>] (<cmd>): <message>` to pinpoint the exact failing step. Empty object keys emit an explicit error with a PowerShell `$alias` quoting hint.

### Command Result Shapes

| Status | Payload |
|---|---|
| `object_created` | `{"status": "object_created", "key": "..."}` |
| `objects_created` | `{"status": "objects_created", "keys": ["..."]}` |
| `affected` | `{"status": "affected", "count": N}` |
| `changed` | `{"status": "changed", "changed": true \| false}` |
| `ok` | `{"status": "ok"}` |

### Command Catalog (66 Implemented Commands)

Run `duckx-cli schema` (or `duckx-cli schema --cmd <name> --json`) for the live authoritative list of all **66 commands**, **21 payload kinds**, and **55 built-in nodes** with exact JSON field schemas and default values.

#### Object Creation (12)

- `add_object` — `name`, `kind`; opt: `data`, `x`, `y`, `rotation`, `scale_x` (`1.0`), `scale_y` (`1.0`), `parent_key`, `as` (for `kind: "path"`, local geometry is automatically shifted to origin `(0, 0)` while adjusting `translation` so world bounds stay exact)
- `add_path` — `name`, `d` (SVG path string supporting `M`/`L`/`C`/`Q`/`A`/`Z` and multiple subpaths); opt: `x`, `y`, `fill_rule` (`"evenodd" | "nonzero"`), `corner_radius`, `fill`, `stroke`, `stroke_width`, `stroke_align`, `parent_key`, `as` (shifts local geometry to `(0, 0)` and adjusts `translation` automatically)
- `add_rect` — `name`, `width`, `height`; opt: `x`, `y`, `corner_radius`, `fill`, `stroke`, `stroke_width`, `stroke_align`, `parent_key`, `as`
- `add_ellipse` — `name`, `width`, `height`; opt: `x`, `y`, `fill`, `stroke`, `stroke_width`, `stroke_align`, `parent_key`, `as`
- `add_polygon` — `name`, `sides`, `width`, `height`; opt: `x`, `y`, `fill`, `stroke`, `stroke_width`, `stroke_align`, `parent_key`, `as`
- `add_line` — `name`, `from: [x, y]`, `to: [x, y]`; opt: `stroke`, `stroke_width` (`2.0`), `arrow_start`, `arrow_end`, `stroke_dashed`, `parent_key`, `as`
- `add_text` — `name`, `text`; opt: `x`, `y`, `width` (`240.0`), `font_size` (`16.0`), `color`, `fill`, `align`, `parent_key`, `as`
- `add_frame` — `name`; opt: `x`, `y`, `width` (`360.0`), `height` (`240.0`), `fill`, `stroke`, `stroke_width`, `corner_radius`, `as`
- `add_node` — `name`, `kind`; opt: `params`, `output`, `collapsed`, `x`, `y`, `parent_key`, `as`
- `add_custom_node` — `name`, `custom`; opt: `x`, `y`, `parent_key`, `as`
- `add_image` — `name`, (`file_path` XOR `bytes_base64`); opt: `width`, `height` (auto-detected if omitted), `x`, `y`, `parent_key`, `as`
- `add_svg` — `name`, (`svg` string, `file_path`, or `bytes_base64`); opt: `width` (`120.0`), `height` (`120.0`), `color`, `preserve_colors` (`true`), `x`, `y`, `parent_key`, `as`

> Vector path commands (`add_path`, `add_rect`, `add_ellipse`, `add_polygon`, `add_object` with `kind: "path"`, `patch_object`) accept all 6 `Paint` variants on `fill` and `stroke`: solid `{r,g,b,a}`, `linear`, `radial`, `conic`, `diamond`, and `freeform` (inspect with `duckx-cli schema --kind path`).

#### Updates, Transforms, Assets & Metadata (12)

- `patch_object` — `key`, `patch` (recursive JSON merge patch; cannot change node `kind` or patch `group` directly; patching a `node:*` object preserves desktop-measured `height` when `height`/`height_locked` are omitted)
- `set_transform` — `key`; opt: `x`, `y`, `rotation` (radians), `scale_x`, `scale_y`
- `set_size` — `key`, `width`, `height`
- `move_by_key` — `key`, `x`, `y`
- `nudge_by_keys` — `keys`, `dx`, `dy`
- `rename_by_key` — `key`, `name`
- `set_url` — `key`; opt: `url` (`null` clears)
- `replace_image` — `key`, (`file_path` XOR `bytes_base64`); opt: `width`, `height`
- `set_object_meta` — `key`, `meta_key`; opt: `value` (`null` removes)
- `set_document_meta` — `meta_key`; opt: `value` (`null` removes)
- `delete_by_keys` — `keys`
- `duplicate_by_keys` — `keys`; opt: `offset_x`, `offset_y`, `as`

#### Hierarchy, Grouping, Masks & Z-Order (6)

- `set_parents` — `changes: [{ key, parent_key? }]`
- `group_by_keys` — `keys`; opt: `name` (defaults to `"Group"`), `as`
- `ungroup_by_key` — `key`; opt: `as`
- `make_clipping_mask` — `keys`; opt: `name`, `as` (initializes Clip Group bounds from the mask path's tight AABB and optionally names the Clip Group in the same undo transaction)
- `release_clipping_mask` — `key`
- `reorder_by_keys` — `keys`, `movement: "front" | "forward" | "backward" | "back"`

#### Layout, Alignment & Distribution (4)

- `place_relative` — `key`, `anchor_key`, `relation` (`"right_of"`, `"left_of"`, `"below"`, `"above"`, `"inside_center"`, `"inside_top_left"`, `"inside_top_right"`, `"inside_bottom_left"`, `"inside_bottom_right"`); opt: `gap` (`0.0`), `align` (`"start" | "center" | "end"`, default `"start"`)
- `stack_layout` — `keys`, `direction: "row" | "column"`; opt: `gap` (`0.0`), `align` (`"start" | "center" | "end"`), `padding` (`0.0`), `frame_key`, `fit_frame` (`false`)
- `align_by_keys` — `keys`, `kind` (`"left" | "center_h" | "right" | "top" | "center_v" | "bottom"`); opt: `target` (`"auto" | "selection" | "key_object" | "parent_frame"`), `key_object`
- `distribute_by_keys` — `keys` (≥ 3), `kind: "horizontal" | "vertical"`

#### Vector Path Operations (5)

- `pathfinder` — `op` (`"unite" | "subtract" | "intersect" | "exclude" | "divide" | "trim" | "merge" | "crop"`), `keys`; opt: `as`
- `make_compound_path` — `keys`; opt: `fill_rule` (`"evenodd" | "nonzero"`), `as`
- `release_compound_path` — `key`; opt: `as`
- `outline_stroke` — `keys`
- `set_path_fill_rule` — `key`, `fill_rule: "evenodd" | "nonzero"`

#### Node Graph Wiring & Grouping (5)

- `connect_by_keys` — `from_key`, `from_socket`, `to_key`, `to_socket`
- `rewire_by_keys` — `from_key`, `from_socket`, `to_key`, `to_socket`
- `disconnect_by_keys` — `to_key`, `to_socket`; opt: `from_key`, `from_socket`
- `group_nodes_by_keys` — `keys`; opt: `as`
- `place_node_on_wire` — `name`, `kind`, `to_key`, `to_socket`; opt: `params`, `from_key`, `from_socket`, `x`, `y`, `as`

#### Selection, History & Transactions (6)

- `select_by_keys` — `keys`
- `undo` / `redo`
- `begin_transaction` — opt: `label`
- `commit_transaction` / `abort_transaction`

### Canonical Payload Kinds & Node Kinds

- **21 Canonical Payload Kinds:** `path`, `image`, `animated_image`, `svg`, `text`, `code_block`, `markdown`, `bookmark`, `todo_list`, `scheduled_tasks`, `copy_files`, `ascii_artboard`, `comic_grid`, `frame`, `group`, `draw`, `line`, `node`, `flow`, `plugin_object`, `placeholder`.
  - Kind aliases accepted by `query` / `schema`: `code` → `code_block`, `todo` → `todo_list`, `rect`/`rectangle` → `path`.
- **55 Built-in `NodeKind` Names (`snake_case`):**
  - **Input / Output:** `image_output`, `value`, `output`, `image_input`, `blank`, `color`
  - **Image — Color & Tone:** `light`, `white_balance`, `tone_curve`, `color_mixer`, `color_grading`, `color_calibration`, `black_and_white`, `lut_3d`, `color_ramp`, `invert`, `levels`, `hsl`, `threshold`
  - **Image — Detail & Effects:** `presence`, `sharpen`, `denoise`, `vignette`, `film_grain`, `glow`, `depth_of_field`, `filters`, `noise`
  - **Image — Geometry & Lens:** `crop_straighten`, `lens_correction`, `offset`, `resize_image`, `transform`, `tile`
  - **Image — Composite & Matte:** `blending_effect`, `mix`, `chroma_key`, `channels`, `photo_mask`, `rasterize`, `scopes`
  - **Path:** `create_outline`, `fill_stroke`
  - **Math & Logic:** `math`, `vector_math`, `map_range`, `clamp`, `vector_xy`, `sum`, `boolean`, `logic`, `compare`, `if_else`
  - **Utilities:** `node_group`, `reroute`

Inspect any kind's defaults and sockets with `duckx-cli schema --kind <kind>` (e.g. `duckx-cli schema --kind node:levels`).

---

## 5. Lint Rules

`duckx-cli lint` (and `exec --critique` / `exec --strict`) checks document geometry, assets, and graph integrity with a default overlap tolerance of `1.0` world unit. In JSON reports, `ok` is `true` when `error_count == 0`, while `--strict` fails with exit code `3` whenever **any** finding (error or warning) is present.

| Code | Severity | Trigger Condition |
|---|---|---|
| `DEGENERATE_BOUNDS` | `error` | Non-finite transform (`x`, `y`, `scale`, `rotation`) or non-finite world AABB. |
| `MISSING_ASSET` | `error` | `image` or `svg` payload references an asset digest missing from the package. |
| `ZERO_SIZE` | `warning` | World AABB width or height `<= 1e-3` (excludes `group`, `line`, and `flow`). |
| `UNCONNECTED_SINK` | `warning` | `node:image_output` sink has no incoming connections. |
| `NOISE_PIXEL_BUDGET` | `warning` | Unwired `node:noise` asks for more than `2048×2048` pixels. |
| `OVERFLOW_FRAME` | `warning` | Child of a `frame` extends past its parent frame's bounds beyond `1.0`. Skip with `--no-overflow`. |
| `SIBLING_OVERLAP` | `warning` | Two leaf siblings (excluding `frame`, `group`, `line`, `draw`, `flow`, and clip-group children) overlap by `> 1.0` on both X and Y. Intentional label overlays (`text`/`svg` drawn in front of an enclosing `path`/`image`) are exempted. Skip with `--no-overlap`. |
| `OCCLUDED_TEXT` | `warning` | A non-text sibling is stacked **in front of** a `text` object in z-order and overlaps it by `> 1.0`. Skip with `--no-overlap`. |
| `TEXT_OVERFLOW` | `warning` | Estimated wrapped line height (ASCII + non-ASCII/CJK/Thai heuristics) exceeds `text.height` by more than half a line. Skip with `--no-text-overflow`. |
| `LOW_CONTRAST` | `warning` | WCAG 2.1 contrast ratio between `text.color` and an explicit backdrop (`text.fill` → enclosing `path` fill → parent `frame` fill) is `< 3.0:1`. Unbacked root text is skipped. Skip with `--no-contrast`. |
| `FLOW_CROSSES_OBJECT` | `warning` | Resolved `flow` curve passes strictly inside an unrelated leaf object's bounds. Skip with `--no-flow-crossing`. |
| `FLOW_DETACHED` | `warning` | One or both ends of a `flow` are not attached to an object. |
| `FLOW_POINTER_UNLABELED` | `info` | A `flow` pointer end has no `note` describing the spot. Ignored by automatic `critique_text()`. |

---

## 6. MCP Server (`duckx-cli mcp`)

`duckx-cli mcp` exposes a stateful in-memory `Session` over line-delimited **JSON-RPC 2.0** on stdin/stdout (`protocolVersion: "2024-11-05"`), tracking `epoch`, `dirty`, `stale_render`, and named in-memory checkpoints.

### Startup Flags & Logging

```bash
duckx-cli mcp [--file|-f <file.duckx> | <file.duckx>] [--attach [<auto|id|file>]] [--profile <full|compact>] [--no-images] [--log <path.jsonl>] [--no-fs | --allow-dir <dir>]
```

- `--file` / `-f` (or positional `<file.duckx>`): optionally pre-load a document at startup.
- `--attach [<auto|id|file>]`: attach directly to a running Duckx Canvas desktop window over the loopback Live AI Bridge (defaults to `"auto"`).
- `--profile <full|compact>`: `compact` exposes a lean 4-tool schema (`document`, `exec`, `inspect`, `tx`), defaults to raw compact text output, and suppresses inline base64 images for non-vision / local models.
- `--no-images`: suppress all inline base64 image blocks while keeping the full tool catalog available.
- `--log <path.jsonl>` (or environment variable `DUCKX_MCP_LOG`): appends one JSONL entry per `tools/call` (`rec`, `tool`, `epoch`, `ms`, `ok`, `dirty`, `stale_render`, `images`, `args`, `summary`).
- `--allow-dir <dir>` / `--no-fs`: enforce filesystem sandboxing (mutually exclusive).

Unknown tool argument keys are rejected immediately with the list of valid arguments for that tool.

### MCP Client Configuration

```json
{
  "mcpServers": {
    "duckx": {
      "command": "duckx-cli",
      "args": [
        "mcp",
        "--allow-dir", "/path/to/workspace",
        "--log", "/path/to/workspace/mcp.jsonl"
      ]
    }
  }
}
```

### Local / Non-Vision Model Profile (`--profile compact --no-images`)

Use this configuration when connecting a text-only or small-context local LLM (e.g., Ollama / LM Studio) directly to a live Duckx Canvas window without spending tokens on screenshots or unused tool schemas:

```json
{
  "mcpServers": {
    "duckx-local": {
      "command": "duckx-cli",
      "args": [
        "mcp",
        "--attach",
        "--profile", "compact",
        "--no-images"
      ]
    }
  }
}
```

### Exposed MCP Tools (`full`: up to 8 tools / `compact`: 4 tools)

| Tool | Feature Gate | Arguments & Purpose |
|---|---|---|
| `document` | Core | `{ action: "new" \| "open" \| "save" \| "instances" \| "attach" \| "detach", path?, target?, allow_recovery? }` — Create, load, or save a `.duckx` v3 package, or attach/detach the live loopback desktop bridge. |
| `exec` | Core (`preview`, `sync_metrics` require `render`) | `{ commands, atomic? (default true), sync_metrics?, lint?, strict?, text?, save?, allow_recovery?, preview?, label?, agent_name?, color?, instant? }` — Run a JSON command batch (with `"as"`/`"$alias"`). Always returns a compact delta `observation` (`+`/`~`/`-`, `unchanged(N)`, signed parent margins) and zero-token-when-clean `critique` on warnings/errors; `strict: true` rolls back on lint errors/warnings (headless & live), `preview` returns an inline PNG image block in **both headless and live attached modes** (via `LiveRequest::Export`, suppressed under `--no-images` / `compact`), and `text: true` (default in `compact`) returns raw text. |
| `inspect` | Core | `{ mode?: "observe" \| "spatial" \| "map" \| "summary" \| "full" \| "context" \| "get" \| "query" \| "lint" \| "schema" \| "sockets" \| "flows" \| "share_encode" \| "share_decode", ref?, tree?, keys?, kind?, cmd?, name?, parent?, in_rect?, width?, height?, full?, sockets?, text?, check_overlap?, check_overflow?, code?, keep_local_paths? }` — Non-vision spatial overview (`observe`), relation/occlusion graph (`spatial`), semantic ASCII minimap (`map`), live editor context (`context`), deterministic linter, schemas (`kind`/`cmd`), sockets (`mode: "sockets"` accepts `ref`, `name`, or `keys` in both headless and live modes in addition to `kind`), flow graph (`flows`), or node share codes. |
| `tx` | Core | `{ action: "undo" \| "redo" \| "checkpoint" \| "rollback" \| "list_checkpoints", tag? }` — Instant undo/redo or named `.duckx` snapshots before exploratory edits (supported in both headless and live attached modes). |
| `export` | `render` | `{ out?, paths?, ref?, frame?, keys?, scale?, padding?, bg?, inline_image? (default true) }` — Rasterize or export canvas, `ref`, keys, or a Frame to `png`/`jpg`/`webp`/`bmp`/`tga`/`qoi`/`tiff`/`svg` files and/or an inline MCP image block in **both headless and live attached modes** (suppressed under `--no-images` / `compact`). |
| `render_node` | `render` | `{ sink?, out?, format?, max_edge?, plugins_dir?, models_dir?, inline_image? (default true) }` — Evaluate an `image_output` node graph in **both headless and live attached modes** (via `LiveRequest::RenderNode`, running off the UI thread) with optional `max_edge` fast uniform-scale previews, emitting metadata (`channels`, `has_alpha`, `custom_channels`), optional file output, and/or an inline image block (suppressed under `--no-images` / `compact`). |
| `plugins` | `plugins` | `{ action, id?, target_kind?, file?, importer?, inputs?, params?, full?, plugins_dir?, models_dir? }` — Manage and run Python add-ons (nodes, tools, objects, scripts, importers, events). |
| `presets` | `plugins` | `{ action, id?, name?, tool_id?, keys?, dir?, x?, y? }` — Manage and stamp reusable Workflow Tool Presets. |

- **Headless / Live `exec`:** Use `duckx-cli exec` (with `--live` to target a running window). Note: for multi-step iterative editing, prefer `duckx-cli mcp --attach` (or a built release binary) over repeated `cargo run -p duckx-cli` invocations to avoid Cargo startup overhead (~0.5s per command) and receive inline PNG previews directly.

1. **Use 1-turn fused `exec` calls:** Combine `commands` with `lint: true`, `save: true`, and `preview: { "frame": "Card", "padding": 16 }` so editing, validation, saving, and visual inspection happen in one round-trip.
2. **Use `"as"` / `"$alias"` and layout helpers:** Avoid manual coordinate arithmetic by placing children inside a Frame and running `stack_layout` (`fit_frame: true`) and `place_relative`.
3. **Checkpoint before big changes:** Call `tx({ action: "checkpoint", tag: "before_refactor" })` so you can roll back cleanly if the preview does not look right.

---

## 7. End-to-End Recipes

### Recipe 1: Build & Render a UI Card Frame in One Command

Create `card.json`:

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

Run atomically with strict linting and preview rendering:

```bash
duckx-cli exec board.duckx --create --commands card.json --atomic --strict --render preview.png --allow-dir . --json
```

### Recipe 2: Build & Render an Image Processing Node Graph

Create `graph.json`:

```json
[
  { "cmd": "add_node", "name": "Color", "kind": "rgb_color", "params": { "r": 64.0, "g": 140.0, "b": 230.0 }, "x": 0, "y": 0, "as": "src" },
  { "cmd": "add_node", "name": "Levels", "kind": "levels", "params": { "gamma": 1.4 }, "x": 280, "y": 0, "as": "lvl" },
  { "cmd": "add_node", "name": "FinalOut", "kind": "image_output", "x": 560, "y": 0, "as": "sink" },
  { "cmd": "connect_by_keys", "from_key": "$src", "from_socket": "image", "to_key": "$lvl", "to_socket": "image" },
  { "cmd": "connect_by_keys", "from_key": "$lvl", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
]
```

Build the document and render the sink node to TIFF:

```bash
duckx-cli exec pipeline.duckx --create --commands graph.json --atomic --json
duckx-cli render-node pipeline.duckx --sink FinalOut --out output.tif --format tiff --json

# Or evaluate & inspect sockets live against a running desktop window (fast 1024px preview)
duckx-cli sockets --live --ref FinalOut --json
duckx-cli render-node --live --sink FinalOut --max-edge 1024 --out preview.png --json
```

### Recipe 3: Inspect, Validate & Multi-Format Export in CI

```bash
# Query frames in the document
duckx-cli query board.duckx --kind frame --json

# Fail CI (exit code 3) if any overlap, overflow, or asset issue is detected
duckx-cli lint board.duckx --strict --json

# Export a specific Frame to both PNG and WebP in one pass
duckx-cli export board.duckx --frame Card --padding 16 --bg "#ffffff" --out card.png --out card.webp --json
```

### Recipe 4: Safe Iterative Editing via MCP

1. Open the workspace file:
   `document({ "action": "open", "path": "board.duckx" })`
2. Snapshot the current state before experimenting:
   `tx({ "action": "checkpoint", "tag": "before_layout" })`
3. Apply changes, validate, save, and visually inspect in a single call:
   `exec({ "commands": [...], "atomic": true, "lint": true, "save": true, "preview": { "frame": "Card", "padding": 16 } })`
4. If the preview needs a reset, restore immediately:
   `tx({ "action": "rollback", "tag": "before_layout" })`

### Recipe 5: Non-Vision / Local Model Workflow on Live Bridge

Start the server with `duckx-cli mcp --attach --profile compact --no-images`, then:

1. Check the active desktop viewport and user selection:
   `inspect({ "mode": "context" })`
2. Snapshot before editing:
   `tx({ "action": "checkpoint", "tag": "before_card" })`
3. Execute a batch with automatic rollback on layout/visual lint warnings:
   `exec({ "commands": [...], "strict": true, "label": "Login Card" })`
4. Verify composition via text-only spatial graph and ASCII minimap (0 image tokens):
   `inspect({ "mode": "spatial" })`
   `inspect({ "mode": "map", "width": 48, "height": 16 })`
5. Roll back cleanly if the layout needs another pass:
   `tx({ "action": "rollback", "tag": "before_card" })`

### Recipe 6: Live Bridge CLI Workflow (SVG Path + Live Preview & Checkpoints)

With Duckx Canvas open (saved or unsaved `Untitled`):

```bash
# 1. Discover the running window and inspect existing objects in the viewport
duckx-cli live list --json
duckx-cli live context --json
duckx-cli inspect --live --text

# 2. Save a checkpoint before drawing
duckx-cli live checkpoint before_mascot

# 3. Draw an SVG path + named group directly on the live canvas and render a preview PNG
duckx-cli exec --commands mascot.json --live --atomic --label "Draw Mascot" --color "#ff7e38" --render preview.png

# 4. Export a single group as SVG or inspect lint/query/flows live
duckx-cli export --live --ref "Dino Mascot" --out mascot.svg
duckx-cli query --live --kind path --json
duckx-cli lint --live --strict

# 5. Undo, roll back, or save when ready
duckx-cli live undo
duckx-cli live rollback before_mascot
duckx-cli live save board.duckx
```

Example `mascot.json` using `add_path` and named `group_by_keys`:

```json
[
  {
    "cmd": "add_path",
    "name": "Body",
    "d": "M 20 80 C 20 20 120 20 120 80 C 120 120 20 120 20 80 Z",
    "x": 200,
    "y": 150,
    "fill_rule": "nonzero",
    "fill": { "kind": "linear", "start": [0, 0], "end": [1, 1], "stops": [{ "offset": 0, "color": { "r": 1.0, "g": 0.65, "b": 0.2, "a": 1.0 } }, { "offset": 1, "color": { "r": 0.6, "g": 0.35, "b": 1.0, "a": 1.0 } }] },
    "as": "body"
  },
  {
    "cmd": "add_ellipse",
    "name": "Eye",
    "x": 248,
    "y": 190,
    "width": 14,
    "height": 20,
    "fill": { "r": 0.1, "g": 0.0, "b": 0.3, "a": 1.0 },
    "as": "eye"
  },
  { "cmd": "group_by_keys", "name": "Dino Mascot", "keys": ["$body", "$eye"] }
]
```
