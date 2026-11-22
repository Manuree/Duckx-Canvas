# Architecture — Duckx Canvas

> Living document. Docs first; code follows this file.
> Legacy reference (read-only): `E:\Work\Duckx-GPUI`
> Agent rules: see `AGENTS.md`

## 1. Purpose

Duckx Canvas is a GPU-accelerated infinite canvas and graphic editor
(Rust + GPUI). This document defines layers, module boundaries, and
non-negotiable design decisions for the clean-slate rewrite.

## 2. Goals & Non-Goals

### Goals
- **Headless Core + Pluggable UI (Blender-inspired):** Strictly separate core data, context, and operators (`duckx-core`) from the UI frontend so future platforms (Desktop GPUI, Mobile/Tablet GPUI, Web/Wasm, CLI) can share 100% of business logic.
- **Reusable Canvas & Floating Island UI Kit (`gpui-duckx`):** Package theme tokens, GPUI primitives, and Floating Island chrome into a standalone, reusable UI kit (`gpui-duckx`) modeled after `gpui-kit`, suitable for Duckx Canvas and other GPUI applications.
- **UI-First Storybook Workflow (`gpui-duckx-story`):** Design, preview, and interact with `gpui-duckx` components and Floating Islands in a lightweight standalone Storybook app *before* wiring them into the full canvas engine.
- **Extreme Performance at Scale:** Smooth 120+ FPS pan/zoom/transform even with thousands of objects and high-resolution images on an infinite board.
- **Canvas-first UX (Floating Island UI)**
- **Rich object model + portable `.duckx` format**
- **Self-contained repo** (no dependency on `Duckx-GPUI` paths)

### Non-Goals (v1 rewrite)
- UI mutating document state directly without going through Core Operators
- Monolithic god-files (e.g., 400KB+ `canvas_object.rs` or `render.rs` from legacy)
- Full-document deep-clone snapshots on every small edit or undo step
- Electron / web runtime for the primary desktop app
- Always-on dense chrome competing with the canvas

---

## 3. Core Architectural Pattern: Hybrid `bpy` + High-Performance Rust Engine

Inspired by Blender's architecture (`bpy`), the application is split into a **platform-agnostic Core Engine**, **Shared Theme Tokens**, and **Platform UI Clients**, enhanced with Rust-specific performance patterns (Generational Arena IDs, Structural Sharing / COW, and Spatial Indexing):

```
┌────────────────────────────────────────────────────────────────────────┐
│  UI Storybook (gpui-duckx-story) — dogfoods gpui-duckx umbrella crate  │
│  - Previews & stress-tests UI components with mock UI-only state       │
│  - Built-in Device Viewport Switcher (Desktop vs Mobile/Tablet frame)  │
└───────────────┬────────────────────────────────────────┬───────────────┘
                │        gpui-duckx (Umbrella Kit)       │
                ▼                                        ▼
┌──────────────────────────────────┐  ┌──────────────────────────────────┐
│  Desktop UI (gpui-duckx-desktop) │  │  Mobile UI (gpui-duckx-mobile)   │
│  - Mouse/Keyboard, Hover, Tooltip│  │  - Touch-first, Bottom Sheets    │
└───────────────┬──────────────────┘  └──────────────────┬───────────────┘
                │         ▲                    ▲         │
                │         └──► gpui-duckx-theme ┘        │
                │         (Shared Tokens & Nested Curves)│
                └─────────────────┬──────────────────────┘
                                  │  exec(Op) / modal_update() / poll(Op)
                                  ▼
┌────────────────────────────────────────────────────────────────────────┐
│  duckx-core (Headless Engine — Zero UI / Window Dependencies)          │
│  ┌─────────────────┐  ┌─────────────────┐  ┌────────────────────────┐  │
│  │   duckx::data   │  │  duckx::context │  │      duckx::ops        │  │
│  │ (Arena + Asset  │  │ (Mode, Selection│  │ (Command/Modal + COW   │  │
│  │  Store + R-Tree)│  │  Active, Camera)│  │  History + HostTrait)  │  │
│  └─────────────────┘  └─────────────────┘  └────────────────────────┘  │
└─────────────────────────────────┬──────────────────────────────────────┘
                                  │  Dirty flags / Change events
                                  ▼
┌────────────────────────────────────────────────────────────────────────┐
│  duckx-render (Lyon Tessellation Cache, Async Image & Node Eval)       │
└────────────────────────────────────────────────────────────────────────┘
```

### 3.1 `duckx::data` (like `bpy.data`, optimized with Arena + Asset Deduplication)
- **Data-Block Split (Entity vs Payload):**
  - `Object` holds identity (`ObjectId`), name, hierarchy/frame parent, `Transform2D`, z-index, and a typed handle to its data payload.
  - Heavy assets (`ImageAsset`, `FontAsset`, `SvgAsset`) live in a content-addressed **Asset Store** (`Arc<[u8]>` / `AssetId`) separated from object instances. Cloning an object or taking an undo snapshot never clones raw pixel bytes!
- **Typed Generational Handles (`SlotMap` / Arena IDs):**
  - Instead of raw `u32` + linear `Vec::iter().find()`, objects, visual links, and node connections use generational keys (`ObjectId`, `LinkId`, `ConnectionId`) for $O(1)$ lookup and zero dangling references.
- **Completely unaware of UI frameworks, OS windows, or input devices.**

### 3.2 `duckx::context` (like `bpy.context`)
- Represents the current working context of the user session:
  - `active_object: Option<ObjectId>` and `selected_objects: IndexSet<ObjectId>` ($O(1)$ membership + deterministic order)
  - `mode: EditorMode` (`Object`, `EditPath`, `DrawInk`, `EditText`, etc.) — prevents dozens of scattered `Option<...>` drag/edit flags in app state
  - `viewport: Viewport` (pan, zoom, screen dimensions, world-to-screen matrix)
  - `active_tool: ToolKind`

### 3.3 `duckx::ops` (like `bpy.ops`)
- **Single source of mutation:** Every action that modifies `data` or `context` is encapsulated as an **Operator**.
- **Two-Tier Operator Execution:**
  1. **One-Shot Operators:** (`object.add`, `object.delete`, `z_order.bring_to_front`, `style.apply`)
     - Check `poll(&Context) -> bool`
     - Run `execute(&mut Data, &mut Context, Params) -> OpResult`
     - Push single history entry on completion.
  2. **Modal / Interactive Operators (60–120 FPS Gestures):** (`transform.translate`, `transform.scale`, `transform.rotate`, `canvas.pan`, `draw.ink_stroke`, `select.marquee`, `node.connect`)
     - **`invoke()`**: Captures initial state once when pointer down starts.
     - **`modal_update()`**: Updates live during pointer move at 120 FPS *without* allocating undo snapshots or clearing caches on every frame.
     - **`confirm()` / `cancel()`**: Commits a single net change to the Undo stack on pointer up, or cleanly rolls back to the `invoke` state on `Esc`.

### 3.4 Core vs Platform Boundary (What Lives Where)

| Capability | Owner | How It Works |
|------------|-------|--------------|
| **85–90% Business Logic** (Objects, Transforms, Hit-test, Snapping, Bento layout, Undo/Redo, Node Graph, Image filters, `.duckx` zip I/O) | `duckx-core` + `duckx-render` | Pure Rust, runs identically on Desktop, Mobile, Web, or headless tests. |
| **OS Services Required by Ops** (Text glyph measurement, File Picker paths/bytes, OS Clipboard export) | `PlatformHost` trait | Core defines lightweight traits (`TextMeasurer`, `ClipboardEffects`); the active UI frontend provides the implementation. |
| **Pure UI & OS Window Integration** (GPU surface rendering, Floating Island animations, PIP topmost window, Screen Eyedropper, IME text input) | `gpui-duckx-*` / `duckx-app-*` | Handled natively by the platform UI kit and app shell; sends final values into Core via `ops`. |

### 3.5 Node System (Object Sockets)
- **Every object kind can join the graph.** There is no separate `NodeObject` type as in legacy; processing nodes (Math, Filters, …) are ordinary object kinds that expose sockets like any other.
- **Socket schema per object kind:** each kind declares its inputs/outputs statically: `SocketDef { key: SocketKey, ty: SocketType, dir: In | Out, multi: bool }`.
  - `SocketKey` is a stable string (e.g. `"text"`, `"image"`) — never an index — so `.duckx` files survive socket additions/removals.
  - `SocketType`: `Number`, `Text`, `Color`, `Image`, `Vec2`, `Bool`, `Path`, `Style`. Compatibility (and any implicit conversion) is defined by one table, `types_compatible` in `duckx-core::data::nodes`.
- **Connection:** `Connection { id: ConnectionId, from: (ObjectId, SocketKey), to: (ObjectId, SocketKey) }`.
  - Distinct from visual `Link` (`LinkId`), which carries no data.
  - `node.connect` `poll()` rejects type mismatches and cycles at creation time.
- **Driven values are derived, not stored:** a connected input overrides the object's own property during evaluation; history records only connect/disconnect, never evaluated results.
- **Evaluation:** topological, dirty-propagating, reads payloads via `Arc` (no full-document snapshot as in legacy `ImageEvalSnapshot`); heavy nodes run on the background worker pipeline (§5.5).
- **UI contract (hidden sockets):** only sockets with an existing connection are rendered. The schema is available as `socket_defs`. Runtime queries (`get_socket`, `outputs`, `compatible_inputs`) stay unwired until the socket picker needs them.

---

## 4. Reusable UI Kit (`gpui-duckx`) & Storybook (`gpui-duckx-story`)

We build and preview UI components in isolation **before** assembling the full application, packaged as a reusable GPUI UI kit for Canvas & Floating Island applications:

### 4.1 Multi-Crate UI Kit Separation
1. **`gpui-duckx` (Umbrella Facade Crate):**
   - Single-dependency entry point for applications (similar to `gpui-kit`), providing `gpui_duckx::init(cx)`, `gpui_duckx::prelude::*`, and clean namespace re-exports (`theme`, `primitives`, `desktop`).
2. **`gpui-duckx-theme` (Platform-Agnostic Design Tokens):**
   - Pure Rust crate that loads `duckx-light.json` / `duckx-dark.json` / `catppuccin-mocha.json` (`kind: "duckx-theme"`).
   - Owns the **Frame System** tokens (Large / Medium / Small radius + padding, `radius_min`; gap = container padding), validates the **Nested Curves Rule** (\(R_{\text{outer}} = R_{\text{inner}} + \text{padding}\)) — see `DESIGN.md` §3 — and provides density/scale tokens for **Desktop** (compact pointer targets) vs **Mobile/Tablet** (44px+ touch targets).
3. **Platform UI Component Crates (`gpui-duckx-primitives`, `gpui-duckx-desktop`, future `gpui-duckx-mobile`):**
   - Pure UI component libraries (Buttons, Sliders, Switches, ColorPickers, Floating Islands).
   - Contain **only UI-related presentation logic** (hover, active state, local dropdown open/close, slider scrubbing). They do **not** depend on `duckx-core` directly—they accept simple props/callbacks, making them 100% testable in the Storybook and reusable across any GPUI app.
   - Shared GPUI primitives live in `gpui-duckx-primitives` while platform-specific layouts (Desktop side toolbars & hover tooltips vs Mobile bottom docks & touch sheets) live in `gpui-duckx-desktop` / `gpui-duckx-mobile`.
4. **`gpui-duckx-story` (Interactive UI Storybook App):**
   - A runnable lightweight app that dogfoods `gpui-duckx` to preview and tweak all UI components and Floating Islands.
   - **Device & Platform Switcher:** On Desktop, `gpui-duckx-story` can switch between:
     - **Desktop Mode:** Renders `gpui-duckx-desktop` components full-window.
     - **Mobile / Tablet Simulator Frame:** Draws an interactive device frame (e.g., Phone `390×844` or Tablet `1024×768`) on screen and renders touch-density components inside it with touch-scale tokens.
   - **Live Theme Inspector:** Tweak colors, radii, gaps, and shadows live and watch both Desktop and Touch components update in real time.

---

## 5. Performance Architecture (Improvements Beyond Legacy & Standard Blender)

From inspecting the legacy codebase (`Duckx-GPUI`), we adopt five critical performance upgrades in the new architecture:

### 5.1 Zero-Copy Undo/Redo (COW / Structural Sharing + Delta)
- **Legacy Bottleneck:** `history.rs` cloned the entire `Vec<CanvasObject>` on every snapshot and called `clear_image_caches()` + reset 40+ UI fields on restore.
- **New Design:**
  - Heavy buffers (images, ink points, markdown text) are wrapped in `Arc` inside the Asset/Data store.
  - Document collections use structural sharing (Copy-on-Write / persistent maps or per-object delta transactions) so an Undo/Redo step only touches the specific `ObjectId`s that changed, keeping all unaffected GPU textures and tessellation caches warm.

### 5.2 Spatial Indexing & Viewport Frustum Culling
- **Legacy Bottleneck:** Iterating over all objects for rendering and marquee/click hit-testing.
- **New Design:**
  - `duckx-core` maintains a 2D **Spatial Index (R-Tree / Grid BVH)** of world-space Axis-Aligned Bounding Boxes (AABB), updated incrementally when an object's transform or geometry changes.
  - **Viewport Culling:** On every frame, the UI queries `core.query_viewport(viewport_rect)` and only builds GPUI elements for objects actually visible on screen.
  - **Fast Hit-Testing:** Click selection and marquee selection query the spatial index in $O(\log N)$ instead of scanning every object.

### 5.3 Dirty-Flag & Generation-Tracked Render Cache (`duckx-render`)
- Vector path tessellation (Lyon) and rotated image rasterization are cached per `ObjectId` keyed by `(data_generation, quantized_zoom)`.
- Moving an object (`translate`) only changes its world offset — it **never** re-tessellates paths or invalidates decoded image textures.

### 5.4 Explicit State Machine for Modes & Tools (No Flag Soup)
- **Legacy Bottleneck:** Over 35 separate `Option<...>` and `bool` fields on `CanvasApp` (`path_placing_drag`, `line_endpoint_drag`, `ink_drag_object_id`, `crop_drag`, etc.) that had to be manually cleared on undo/escape.
- **New Design:**
  - Active interaction is a single mutually-exclusive enum (`ActiveModalOp`) owned by `duckx-core`. Canceling or undoing simply drops or aborts the active modal state in one place.

### 5.5 Background Async Worker Pipeline
- Heavy tasks (Image decoding, Crop/Flip, Node Graph evaluation, OCR `ocrs`, Local AI translation, `.duckx` zip compression) run on background worker threads and report progress/completion back via typed events/ops, never blocking the UI render thread.

---

## 6. Proposed Cargo Workspace Layout (Multi-Crate)

To keep the **Canvas & Floating Island UI kit (`gpui-duckx`)** cleanly separated from the Duckx application engine (`duckx-core`):

```
duckx-canvas/
├── Cargo.toml                     # Workspace root
├── crates/
│   ├── gpui-duckx/                # 🧩 Umbrella UI Kit crate (prelude, init, re-exports)
│   │   ├── README.md
│   │   └── src/
│   │       └── lib.rs
│   │
│   ├── gpui-duckx-theme/          # 🎨 Shared Design Tokens, Theme JSON I/O, Nested Curve math
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── tokens.rs          #    Color, radius, spacing, elevation, control state tokens
│   │       ├── scale.rs           #    Density/target scale (Desktop compact vs Mobile touch)
│   │       └── io.rs              #    Load/save duckx-light.json, duckx-dark.json, etc.
│   │
│   ├── gpui-duckx-primitives/     # 🧱 Shared GPUI base widgets (UI-only logic, zero core deps)
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── button.rs          #    Pill, IconSquare, Toolbar, ListRow, TabStrip
│   │       ├── panel.rs           #    Frame / Floating Island container (Large · Medium · Small tiers)
│   │       ├── inputs.rs          #    Slider, Switch, ToggleButton, TextInput, NumberInput, SegmentedControl
│   │       ├── color_picker.rs    #    Color swatch & picker popover
│   │       └── feedback.rs        #    Tooltip, Snackbar, ProgressBar, Modal, Badge
│   │
│   ├── gpui-duckx-desktop/        # 🖥️ Desktop Floating Islands & Chrome layouts
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── title_bar.rs       #    Custom Floating Island window title bar
│   │       ├── tool_dock.rs       #    Left vertical tool island
│   │       ├── object_bar.rs      #    Active object context toolbar
│   │       ├── context_menu.rs    #    Right-click menu & flyout submenus
│   │       ├── selection.rs       #    SelectionOverlay & SelectionMarquee
│   │       ├── nodes.rs           #    SocketPicker, WirePreview, DrivenBadge
│   │       └── modals.rs          #    SettingsModal, AssetsPanel, FindModal
│   │
│   ├── gpui-duckx-mobile/         # 📱 (Future) Mobile/Tablet Touch UI layouts
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── touch_dock.rs      #    Thumb-friendly bottom dock
│   │       └── bottom_sheet.rs    #    Slide-up property & settings sheets
│   │
│   ├── gpui-duckx-story/          # 🖼️ Runnable Storybook App (Phase 1 target, dogfoods gpui-duckx)
│   │   └── src/
│   │       ├── main.rs            #    Standalone window entry for previewing gpui-duckx
│   │       ├── story_shell.rs     #    Sidebar navigation + Canvas backdrop simulator
│   │       ├── device_frame.rs    #    Platform Switcher (Full Desktop vs Phone/Tablet frame)
│   │       ├── theme_inspector.rs #    Live panel to tweak theme tokens & presets in real time
│   │       └── stories/           #    Interactive preview pages (UI-only mock state):
│   │           ├── widget_gallery.rs
│   │           ├── typography.rs  #      Frame, Layout, Text, Icon
│   │           ├── buttons.rs     #      All Button layouts & states (Idle/Hover/Active/Disabled/Driven)
│   │           ├── controls.rs    #      Sliders, Switches, ColorPicker, Tooltips, Modals
│   │           ├── islands.rs     #      Floating Toolbars, Object Bar, Context Menus, Node UI
│   │           └── modals.rs      #      Settings, Assets & Find panels preview
│   │
│   ├── duckx-core/                # 🧠 Headless Engine (pure Rust, zero UI deps)
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── id.rs              #    Generational IDs (ObjectId, AssetId, LinkId, ConnectionId)
│   │       ├── data/              #    Document, AssetStore, SpatialIndex, payloads,
│   │       │                      #    nodes.rs (socket schema) + graph.rs (connections, cycle check, evaluator)
│   │       ├── context/           #    Selection, EditorMode, ToolKind, Viewport
│   │       ├── ops/               #    Operator trait, One-shot ops, Modal ops, History, node connect/disconnect
│   │       ├── math/              #    2D affine transforms, AABB, snapping, bento layout
│   │       ├── io.rs              #    .duckx v1 zip package read/write
│   │       └── legacy.rs          #    Read-only legacy v4 import
│   │
│   ├── duckx-render/              # ⚡ Platform-agnostic rendering prep (Lyon, image/photon)
│   │
│   └── duckx-app-desktop/         # 🚀 Full Desktop App (wires gpui-duckx + duckx-core)
├── scripts/
│   └── fetch-icons.ps1            # Downloads pinned Tabler Icons (not committed)
├── .githooks/
│   └── pre-commit                 # Rejects staged icon/SVG files
└── assets/
    ├── themes/
    ├── icons/tabler/              # Git-ignored; populated by scripts/fetch-icons.ps1
    └── fonts/
```

---

## 7. Core Domains

| Domain | Crate | Responsibility | Notes |
|--------|-------|----------------|-------|
| UI Kit Facade | `gpui-duckx` | Umbrella re-exports (`prelude`, `init`, `theme`, `primitives`, `desktop`) | Single dependency for external & Duckx apps |
| Theme & Tokens | `gpui-duckx-theme` | Appearance JSON, Desktop/Mobile scale | Frame System: `R_outer = R_inner + padding` |
| UI Primitives & Islands | `gpui-duckx-primitives`, `gpui-duckx-desktop`, `gpui-duckx-mobile` | Reusable components & Floating Islands | UI-only logic; zero `duckx-core` coupling |
| UI Storybook | `gpui-duckx-story` | Interactive component & theme preview | Supports Desktop & Mobile frame simulation |
| Data (`data`) | `duckx-core` | Arena objects, AssetStore, Spatial Index | Pure data-blocks |
| Context (`context`) | `duckx-core` | Selection, active object, mode, viewport | Drives `poll()` & UI |
| Operators (`ops`) | `duckx-core` | One-shot + Modal ops + COW Undo/Redo | Only way to mutate document state |
| Persistence (`io`) | `duckx-core` | `.duckx` zip package | Canvas + deduplicated assets |
| Render Prep & Cache | `duckx-render` | Path tessellation, image & node baking | Generation-cached |
| Full Application | `duckx-app-*` | Connects `gpui-duckx` to `duckx-core` | Handles OS integrations (PIP, Eyedropper) |

## 8. Document & File Format

- Native format: `.duckx` (structured compressed package) owned by `duckx-core::io`
- Assets inside `.duckx` are deduplicated by content hash (`AssetId`)
- Must remain portable and self-contained across all platforms
- Schema changes require a migration note in this file

### Migration notes
- **Format version 1:** zip package with `duckx.json` plus `assets/<sha256>` blobs. Object ids are `[index, generation]`. Unknown JSON fields and unknown zip entries are rejected. This loader does not read legacy v4.
- **Format version 1 connections:** optional `connections` array of `{ id, from_object, from_socket, to_object, to_socket }` with string socket keys. Packages without it load with no connections.
- **Legacy v4 → new (`duckx-core::legacy`, read-only):**
  - Legacy object id `n` becomes `ObjectId(n:1)`; manifest order becomes z order.
  - Transform: legacy places the scaled box with its top-left at `position` and rotates around that box's center. Core translation = `position + size * (scale - 1) / 2`; `rotation_degrees` becomes radians.
  - Images: `asset_path` bytes are re-hashed into `AssetId` (nanoid names are dropped). Rectangles keep `size` and `radius`; fill/stroke/PIP have no payload field yet.
  - Every other kind, broken object file, `node_connections.json`, `link_relationship.json`, and `frames/` manifest is reported in `LegacyImport`, not dropped silently.
  - Socket mapping: legacy `NodeObject` sockets (`u32` ids) → object-kind `SocketKey`s and `NodeConnection` → `Connection`. Table *(TBD, Phase 4, once node kinds exist)*.

## 9. UI Architecture Principles

- **UI-First Storybook Driven:** Every new component or island is built and verified inside `gpui-duckx-story` before being used in the main app
- **Floating Island:** chrome floats above canvas; default state is quiet
- **Thin UI over Core:** UI dispatches `duckx_core::ops` and renders visible `duckx_core::data`
- **Component-based + builder pattern:** no one-off UI in `main.rs`
- **Events wired by parent views:** components stay reusable across Storybook, Duckx Canvas, and external GPUI apps via `gpui-duckx`
- **Frame System:** every surface is a Large / Medium / Small frame; \(R_{\text{outer}} = R_{\text{inner}} + \text{padding}\), gap = container padding (`DESIGN.md` §3)

Detail design system → `DESIGN.md`.
Product scope & principles → `PRODUCT.md`.

## 10. Development Phases

Phases, priorities, and exit criteria live in `ROADMAP.md`. Summary:

0. **Foundation** — workspace, CI, `DESIGN.md`, open-source prep
1. **UI Kit & Storybook** — `gpui-duckx` (`gpui-duckx-theme` + `gpui-duckx-primitives` + `gpui-duckx-desktop`) + `gpui-duckx-story`, no business logic
2. **Core Engine** — `duckx-core` + `duckx-render` with unit tests and benchmarks
3. **Desktop Vertical Slice** — `duckx-app-desktop` wires `gpui-duckx` UI to `duckx-core` end-to-end
4. **Feature Port** — legacy features by priority, plus the redesigned Node System
5. **Release** — public open-source release
6. **More Platforms** — macOS / Linux, then `gpui-duckx-mobile` / `duckx-app-mobile`

## 11. Related Docs

| File | Role |
|------|------|
| `AGENTS.md` | Write boundaries for AI agents |
| `README.md` | Product overview & features |
| `ARCHITECTURE.md` | Crate boundaries, `bpy` core engine, and `gpui-duckx` UI kit architecture |
| `PRODUCT.md` | Users, principles, feature scope |
| `ROADMAP.md` | Phases, priorities, exit criteria |
| `DESIGN.md` | Tokens, layout, components, accessibility |
| `.agents/skills/gpui-duckx/SKILL.md` | Reusable Agent Skill for building & maintaining `gpui-duckx` UIs |
| `THIRD_PARTY_NOTICES.md` | Third-party assets & crate licenses |
