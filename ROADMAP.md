# ROADMAP

> Each phase has an **Exit** criterion. Do not start the next phase until it is met.
> Architecture details: `ARCHITECTURE.md` · Product scope: `PRODUCT.md`

## Phase 0 — Foundation
- Cargo workspace (`Cargo.toml`, `crates/`), pinned GPUI version
- `DESIGN.md`: color, radius, spacing, typography, elevation, component states
- Port theme JSON (`duckx-light`, `duckx-dark`, `catppuccin-mocha`) from legacy as reference
- Tabler Icons fetch (`scripts/fetch-icons.ps1`) + commit guard (`.gitignore`, `.githooks/pre-commit`) ✅
- CI: `cargo fmt`, `clippy`, `test`, Windows build; CI runs the icon fetch and fails if any icon file is tracked
- CI guard against vendored icons (`.github/workflows/guard.yml`) ✅
- `THIRD_PARTY_NOTICES.md` ✅ (regenerate crate list with `cargo-about` once `Cargo.lock` exists)
- README build-from-source steps ✅
- Open-source prep: LICENSE *(choose license)*, CONTRIBUTING, issue templates

**Exit:** empty workspace builds on CI; `DESIGN.md` defines all tokens.

## Phase 1 — `gpui-duckx` UI Kit & Storybook (no business logic)
1. `gpui-duckx-theme` — tokens, Nested Curves rule, theme JSON load/save
2. `gpui-duckx-primitives` — Button, Slider, Switch, TextInput, ColorPicker, Tooltip, Floating Island panel
3. `gpui-duckx-desktop` — Tool dock, Object bar, Context menu, Settings / Assets modals,
   Socket picker popover, wire drag preview, driven-property indicator
4. `gpui-duckx` — umbrella facade crate (`init`, `prelude`, `desktop` feature) for reuse across GPUI apps
5. `gpui-duckx-story` — story pages, live theme inspector, light/dark switch
6. (Optional) Mobile device frame simulator

**Exit:** every component has a story with all states (idle/hover/active/disabled);
switching theme updates everything live.

## Phase 1.1 — Theme System
1. `gpui-duckx-theme` — `ThemeCatalog` / directory discovery separating built-in (read-only) presets from user themes, duplicate/rename/delete, JSON save/load
2. Global Frame System controls — edit rule inputs (`small.radius`, `medium.padding`, `large.padding`, `radius_min`) and auto-derive `medium`/`large` radii via Nested Curves (`R_outer = R_inner + padding`); shared app-wide, never per-component
3. Theme Manager & Editor UI (`gpui-duckx-desktop` `SettingsModal` + `gpui-duckx-story`) — theme list with swatch previews, edit name, Save/Load/Duplicate/Delete, and live editing of colors, opacity, shadow, and `panel.blur` *(token + translucent surface fallback for now; real glass backdrop blur over canvas depends on `duckx-render` / GPUI support in Phase 2–3)*

**Exit:** in `gpui-duckx-story`, a user can switch themes from the list, duplicate and rename a theme, adjust colors/opacity/blur/shadow and global frame rules with live updates, and save/reload the JSON file without losing changes.

## Phase 2 — Core Engine (headless)

Work one slice at a time. Each slice ends with `cargo test -p duckx-core` green.
Do not start a slice until the previous one is checked off.
All slices have landed. The 10k pan/hit-test benchmark meets its budget.

### 2.1 Identity
- [x] 2.1.1 `duckx-core` crate in the workspace (pure Rust, no GPUI)
- [x] 2.1.2 Generational keys: `ObjectId`, `LinkId`, `ConnectionId`
- [x] 2.1.3 `Arena`: insert, get, get_mut, remove, reuse slot, stale key returns `None`
- [x] 2.1.4 `AssetId` as a 32-byte content digest, not a slot key
- [x] 2.1.5 Unit tests: generation bump, stale handle, retired slot at `u32::MAX`

### 2.2 Data
- [x] 2.2.1 `Transform2D` + world AABB
- [x] 2.2.2 `Object` record: name, parent, transform, z-index, payload id
- [x] 2.2.3 Payloads: `Rectangle` and `Image` (`Image` stores `AssetId` only)
- [x] 2.2.4 `AssetStore`: insert bytes, dedup by digest, `Arc<[u8]>`, retain/release
- [x] 2.2.5 `Document` owns objects + assets
- [x] 2.2.6 Tests: duplicate bytes share one `AssetId`; cloning an object does not clone pixels

### 2.3 Context
- [x] 2.3.1 `EditorMode` and `ToolKind`
- [x] 2.3.2 Selection: ordered set + `active_object`
- [x] 2.3.3 `Viewport`: pan, zoom, screen size, world ↔ screen
- [x] 2.3.4 `Session` holds `Document` + `Context` as separate fields
- [x] 2.3.5 Tests: select/deselect order, zoom/pan round-trip

### 2.4 Operators
- [x] 2.4.1 `Operator` trait: `poll`, `execute`, `OpResult`
- [x] 2.4.2 One-shot: `object.add`, `object.delete`
- [x] 2.4.3 Modal translate: `invoke` / `modal_update` / `confirm` / `cancel`
- [x] 2.4.4 Single `ActiveModalOp` (no parallel gestures)
- [x] 2.4.5 Tests: `modal_update` does not record history; `cancel` restores invoke state

### 2.5 History
- [x] 2.5.1 Per-object delta (no full-document clone)
- [x] 2.5.2 Undo and redo of one committed op
- [x] 2.5.3 Asset `Arc` stays shared across undo
- [x] 2.5.4 Tests: undo touches only the changed `ObjectId`

### 2.6 Spatial index
- [x] 2.6.1 Incremental AABB index
- [x] 2.6.2 `query_viewport`
- [x] 2.6.3 Point hit-test, topmost z-order wins
- [x] 2.6.4 Tests, including a 10k-object query smoke test
- [x] 2.6.5 Release benchmark: one pan (`pan_by_screen` + `query_viewport`) and one point hit-test on 10k objects each stay under 1 ms (`cargo bench -p duckx-core --bench spatial_10k`)

### 2.7 Nodes
- [x] 2.7.1 `SocketKey`, `SocketType`, `SocketDef` per object kind (incl. source-only `Image`: `image`, `width`, `height`, `name`)
- [x] 2.7.2 `Connection` distinct from visual `Link`
- [x] 2.7.3 `node.connect` / `node.rewire` reject type mismatch and cycles
- [x] 2.7.4 Pull-based Output-sink background evaluation + lightweight synchronous scalar eval; history stores nodes & wires only

`get_socket`, `compatible_inputs`, and `upstream_subgraph` drive the `get_socket()` toolbar flow and pull-based worker graph.

### 2.8 New `.duckx` package (v2)
- [x] 2.8.1 Split-JSON zip package (`manifest.json`, `canvas.json`, `objects.json`, `graph/nodes.json`, `graph/wires.json`, `assets/<sha256>.<ext>`)
- [x] 2.8.2 Round-trip objects, nodes, wires, and content-addressed assets
- [x] 2.8.3 Unknown future fields and unexpected zip entries are rejected

### 2.9 Legacy v4 loader
Imports images and rectangles. Other kinds, node connections, link relationships, and frames are reported as skipped; full parity moves to Phase 4.
- [x] 2.9.1 Read legacy version 4 into the new document (`load_legacy_v4`, read-only)
- [x] 2.9.2 Fixture test against `The Canvas.duckx` (committed demo fixture at repository root; `DUCKX_LEGACY_SAMPLE` can override its path)
- [ ] 2.9.3 v4 node socket → `SocketKey` mapping table — Phase 4, once node kinds exist

### 2.10 `duckx-render` — after 2.5
Needs a data generation on each object so caches can stay warm.
- [x] 2.10.1 Lyon tessellation cache keyed by `(ObjectId, generation, quantized zoom)`
- [x] 2.10.2 Translate does not re-tessellate
- [x] 2.10.3 Async image decode into the asset store

**Exit:** unit tests pass; benchmark of 10k objects keeps pan and hit-test under 1 ms each;
the sample `The Canvas.duckx` loads its images and rectangles at the saved bounds and reports every skipped object.

## Phase 3 — Desktop App: Vertical Slice
- `duckx-app-desktop` wires `gpui-duckx` components to Core
- Minimal flow: Rectangle + Image → select → move/scale/rotate → undo/redo → save/open
- Theme persistence & OS integration: user themes folder, remember active theme in app config, native Import/Export JSON dialogs, and feed canvas/handle/node tokens into the renderer

The work surface lives in `gpui-duckx` (`CanvasWorkspace`, `CanvasStage`). The app projects a session into those view models and dispatches operators. It does not paint or lay out the page itself.

- [x] 3.1 Page shell and place/select — `CanvasWorkspace` + rectangle and image through `object.add`, select via hit-test
- [x] 3.2 Move, scale, and rotate through modal operators
- [x] 3.3 Undo and redo from the page
- [x] 3.4 Save and open `.duckx`
- [x] 3.5 Theme persistence, native theme JSON dialogs, and canvas/handle/node tokens in the renderer

**Exit:** the full loop works end-to-end with zero direct UI mutation of data.

## Phase 4 — Feature Port (from legacy, by priority)
1. **Essentials** — Text, Shapes, Line/Arrow, Frame, Z-order, Copy/Paste, Find, Style clipboard
2. **Content** — Code Block, Markdown, Bookmark, Link, SVG/Emoji, Assets panel
3. **Image tools** — Crop, Flip, Bento, Quick Look, PIP, OCR, Eyedropper
4. **Vector** — Path edit mode, Draw/Ink, Boolean *(new)*
5. **Utilities** — Todo, Scheduled Task, ASCII Artboard, Comic Grid, Copy Files, Table *(new)*
6. **Node System** — pull-based `ImageOutput` sink evaluation (`NodeEvalEngine`), fixed Node `ObjectBar` + `get_socket()` (`Image`: `image`/`width`/`height`/`name`), 21 `NodeKind`s (including `ImageOutput`, image adjustment/filter/channel/transform/blend/resize/blank nodes, plus 7 lightweight scalar/color/vector/compare/logic nodes), `ProcessManager` integration, `.duckx` v2 graph layout *(frame-based width/axis resize + `Ctrl` content scaling implemented)*
7. **AI** — local providers, then cloud *(new)*

Each ported kind also joins `load_legacy_v4`, so the legacy sample stops reporting it as skipped.

**Exit:** feature parity with legacy v0.3.0, plus the redesigned Node System.

## Phase 5 — Release
- Performance pass, installer/updater, docs, screenshots
- Public open-source release

## Phase 6 — More Platforms (future)
- macOS / Linux builds
- `gpui-duckx-mobile` + tablet app on the same `duckx-core`
