![Screenshot 1](Screenshot-1.png)

# 🎨 Duckx Canvas

<p align="center">
  <a href="https://github.com/Manuree/Duckx-Canvas/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/Manuree/Duckx-Canvas?style=flat-square&color=FFC83D&label=release"></a>
  <a href="https://github.com/Manuree/Duckx-Canvas/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/Manuree/Duckx-Canvas/total?style=flat-square&color=FFC83D"></a>
  <a href="https://github.com/Manuree/Duckx-Canvas/actions/workflows/build.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/Manuree/Duckx-Canvas/build.yml?style=flat-square&label=windows%20build"></a>
  <a href="https://github.com/Manuree/Duckx-Canvas/actions/workflows/linux-check.yml"><img alt="Linux check" src="https://img.shields.io/github/actions/workflow/status/Manuree/Duckx-Canvas/linux-check.yml?style=flat-square&label=linux%20check"></a>
  <br>
  <img alt="Rust 1.100+" src="https://img.shields.io/badge/rust-1.100%2B-B7410E?style=flat-square&logo=rust&logoColor=white">
  <img alt="Built with GPUI" src="https://img.shields.io/badge/UI-GPUI-1E1E2E?style=flat-square">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20x64-0078D4?style=flat-square&logo=windows&logoColor=white">
  <img alt="macOS and Linux coming soon" src="https://img.shields.io/badge/macOS%20%7C%20Linux-coming%20soon-lightgrey?style=flat-square">
  <img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square">
</p>

**Duckx Canvas** is a high-performance, GPU-accelerated infinite canvas and graphic editor. Built with **Rust** and powered by **GPUI** (the modern GPU-accelerated UI framework from the creators of Zed Editor), Duckx Canvas is designed to be lightweight, responsive, and aesthetically stunning.

The application follows the **Floating Island UI** design concept, providing a premium, clutter-free user experience with mathematically symmetrical nesting layout structures.

---

## 📚 Documentation

- **[Desktop (GUI) User Guide](docs/GUI.md)** — Installation, canvas navigation, tools, vector editing, image workflows, Node Graph & Object Sockets, AI Translate, themes, and shortcuts.
- **[CLI & MCP Server Guide (`duckx-cli`)](docs/CLI.md)** — Headless `.duckx` v3 automation, JSON command batches (`exec`), layout linting, multi-format export, node rendering, and stdio MCP server recipes.

---

## ✨ Key Features

### 🚀 1. GPU-Accelerated Infinite Canvas
*   **Infinite Panning & Zooming:** Seamless navigation across a limitless board with zero performance degradation.
*   **Lyon Path Tessellation:** High-performance vector graphic rendering for complex shapes.
*   **Workspace Grid:** Optional major/minor grid overlay for alignment while you work.

### 📦 2. Comprehensive Object Model
*   **Images (`ImageObject`):** Drop image files (`png`, `jpg`, `jpeg`, `webp`, `gif`, `bmp`, `ico`) onto the canvas. Support for placing multiple files laid out in an automatic Flexbox grid, scaling with locked aspect ratios, and quantized rotation with image cache optimization.
*   **SVG & Emoji:** Place Tabler icons (outline/filled), custom SVGs, and emoji from the Assets panel — or drop SVG files straight onto the canvas.
*   **Rich Text (`TextObject`):** Customizable text boxes with custom fonts, colors, border styles (solid or dashed), and margins/paddings that dynamically scale relative to the canvas zoom level.
*   **Code Blocks (`CodeBlockObject`):** Insert code snippets with built-in syntax highlighting, customized monospace font support, and line-by-line scrolling.
*   **Live Markdown (`MarkdownObject`):** Write and render formatted Markdown documents side-by-side directly on the infinite canvas.
*   **Bookmark Cards (`BookmarkObject`):** Create visual links and bookmark boxes that resize dynamically to fit their labels, with a jump list for quick navigation.
*   **Grouping Frames & Persistent Groups (`FrameObject` / `Group`):** Create visual Frame boundaries to organize and sync objects (**Append** / **Update from** / **Update to**), group multi-object selections (`Ctrl/Cmd+G` / `Ctrl/Cmd+Shift+G`) with double-click isolation editing, and apply vector **Clipping Masks** (`Make` / `Release Clipping Mask`).
*   **Embedded Hyperlinks:** Attach URLs to supported canvas objects via the ObjectBar Link popover, with a clickable `Go to link` badge on hover.
*   **Shapes & Vector Art:**
    *   *Rectangle:* Corner rounding (radius) and dashed border adjustments.
    *   *Circle/Ellipse:* Customizable circle bounds and properties.
    *   *Polygon:* Adjust the number of sides dynamically from 3 to 64.
    *   *Lines & Arrows:* Draw lines with dashed options and toggle start/end arrowheads.
    *   *Draw/Ink:* Draw freehand sketches using custom pencil/brush colors, thickness, and eraser modes.

### 📋 3. Utility Objects
*   **Todo List:** Interactive checklists on the canvas — tasks with details, reorder, and copy/paste of list data.
*   **Scheduled Tasks:** Timeline-style task bars for planning work visually on the board.
*   **Ascii Artboard:** Full ASCII grid editor (pen, eraser, eyedropper, text, line, rect, fill, table, tree) with light/heavy/double box drawing and one-click copy for the terminal.
*   **Comic Grid:** Manga/comic panel layouts with Object/Edit modes, knife split, in-panel image transform, and Quick Text.
*   **Copy Files:** FROM→TO file-copy widgets with scan/copy flows; on Windows, TortoiseSVN integration from the context menu.

### 🖼️ 4. Image Workflow Tools
*   **Crop & Flip:** Crop images in a dedicated modal; flip horizontally or vertically with async progress feedback.
*   **Extract Text (OCR):** Built-in offline ONNX OCR (**OpenThai 2.2** for Thai + English and **PP-OCRv6 Tiny** for 50 languages, executed purely in Rust via `rten`), plus optional legacy `ocrs` engine.
*   **Bento Grid:** Auto-arrange two or more selected images into a balanced bento layout.
*   **Rectangle from Bounds:** Generate a padded outline rectangle from an image’s bounds.
*   **Quick Look:** Press `Space` to preview selected images.
*   **Picture-in-Picture (PIP):** Float an image in a topmost OS window (On/Off, Lock, Reset).
*   **Copy Image / Save To…:** Copy pixel data to the clipboard or export to a chosen path from the context menu.

### 🛠️ 5. Advanced Editing & Selection Tools
*   **Vector Path Editor & Pathfinder:** Toggle edit mode to modify Bezier paths directly (`Add/delete` anchors, control handles, curve-aware Round Corner), convert **Text to Vector Outline**, and run **Pathfinder / Boolean** operations (`Unite`, `Subtract`, `Intersect`, `Exclude`, `Divide`, `Trim`, `Merge`, `Crop`, `Outline Stroke`).
*   **Interactive Transform & Smart Guides:** Select, scale, and rotate objects with tight-bounds **Snapping & Smart Guides** (edge, center, anchor, and grid snapping; hold `Alt` to expand drafts from center or bypass snap, hold `Shift` to constrain aspect ratio).
*   **Z-Order Controls:** Bring to Front / Forward / Send Backward / Back from the context menu.
*   **Align, Distribute & Nudge:** Align to Selection, Parent Frame, or a designated **Key Object**, distribute objects evenly, and nudge by `10px` (`Arrow`), `1px` (`Ctrl+Arrow`), or `100px` (`Shift+Arrow`).
*   **Style Clipboard:** Copy and paste styles between objects (`Ctrl/Cmd+Alt+C` / `V`), with Style Presets, recent styles per tool, and “Select Same Style” selection.
*   **Global Screen Eyedropper:** Sample any color pixel from your screen globally and apply it instantly to canvas fills, strokes, or theme presets.
*   **Undo / Redo:** Full history stack (`Ctrl/Cmd+Z`, `Ctrl/Cmd+Shift+Z` / `Y`).

### 🤖 6. AI Translate
*   **Local-First AI Providers:** Connect to **Bionic LMStudio** (default) or **Ollama** locally — no API key required.
*   **Cloud & Custom Providers:** Built-in **OpenAI-compatible**, **OpenRouter**, and custom named provider profiles (with API key or environment variable support, live connection testing, and model fetching).
*   **Translate Text & Markdown:** Context-menu Translate flow with language pair, per-provider model override, think mode, streaming, and max-token controls.
*   Configure endpoints, keys, and timeouts under **Settings → AI Providers**.

### 🎨 7. Theme Engine & Modern Design Language
*   **Floating Island UI:** Floating menus, toolbars, property editors, and dialogs with smooth drop shadows.
*   **Assets Panel:** Browse and place from **Assets**, **SVG**, and **Emoji** tabs without leaving the canvas.
*   **Theme Catalog & Customization:** Instantly switch between presets like `Duckx Light`, `Duckx Light Glass`, `Duckx Dark`, `Duckx Dark Deep`, and `Catppuccin Mocha`. Fine-tune specific color, opacity, blur, shadow, or Global Frame System parameters directly within Settings.
*   **Nested Curves Rule:** Ensures mathematical visual balance across components following the formula:
    $$R_{\text{outer}} = R_{\text{inner}} + \text{padding}$$

### 💾 8. Native Save Format (`.duckx`)
*   Saves workspaces in a structured, compressed zip package storing the Canvas state, local fonts, configurations, and extracted image assets in one portable file.
*   Drop a `.duckx` file onto the canvas or use Open to load a workspace.
*   **Auto-Updates:** Checks GitHub Releases for newer builds from Settings → Updates.

### 🧩 9. Node-Based Compositing Editor
*   **Visual Node Graph:** Place and wire up processing nodes directly on the infinite canvas. Drag connections between input/output sockets, with wired values always overriding a node's own body fields, and multi-input sockets (rendered as squares) that accept more than one incoming connection.
*   **Image Processing & Photo Editing Nodes:** `Image Input`, `Image Output` (with live preview and optional auto-save), `Blank`, `RgbColor`, `Channels`, `Resize Image`, `HSL`, `Levels`, `Threshold`, `ChromaKey`, `Filters`, `Invert`, `Transform`, `Blending Effect`, `Mix`, `Depth of Field`, `Noise` (including Film Grain), `Tile`, `Color Ramp`, and `Rasterize` — plus a full **Photo Editing & Color Grading** suite: `Light`, `White Balance`, `Tone Curve`, `Black & White`, `Color Calibration`, `Color Mixer` (8-band selective HSL), `Color Grading` (3-way + Global color wheels), `Presence`, `Vignette`, `Film Grain`, `Glow` (with Halation), `Sharpen`, `Denoise`, `3D LUT` (`.cube`), `Crop & Straighten`, `Lens Correction`, `Offset`, `Photo Mask`, and real-time **Scopes** (`Histogram`, `Waveform`, `RGB Parade`, `Vectorscope`).
*   **Python Add-ons & AI Model Registry:** Extend the node graph and tools with built-in (`built-in-plugins/`) and user-installed (`external-plugins/`) Python add-ons powered by an authenticated loopback sidecar worker, managed Python venv & PyTorch compute backend setup (`Auto`, `CUDA`, `CPU`), local AI model registry, and reusable **Workflow Tool Presets** (Settings → AI / Add-ons).
*   **Path, Math & Utility Nodes:** `Create Outline`, `Fill & Stroke`, `Value`, `Output`, `Math` (add/subtract/multiply/divide), `Vector XY`, `Sum` (totals any number of connected values), `Logic Node`, and `Node Group`.
*   **Incremental Graph Evaluation:** A topologically scheduled, cache-invalidated engine recomputes only the affected subgraph on each change, with background-threaded preview baking for `Image Output` sinks.
*   Node graphs are saved and restored as part of the native `.duckx` format.
*   **Object Sockets:** Canvas objects (`Path`, `Draw`, `Line`, `ComicGrid`, `Image`, `Text`, `SVG`, `Group`) expose `Object` sockets via **Pull Socket** in the ObjectBar or Node toolbar so you can wire canvas items straight into `Rasterize` or `Node Group`, and wire `Image Output` `RGBA` back into `Image` objects for live updates.

### 💻 10. Headless CLI & MCP Server (`duckx-cli`)
*   **Zero-GUI Automation:** Create, inspect, query, edit, lint (`--strict`), rasterize, and export `.duckx` v3 packages and image-processing node graphs headlessly from scripts or CI.
*   **JSON Command Batches (`exec`):** Execute atomic multi-step edits with `"as"` / `"$alias"` object wiring, SVG `d` vector creation (`add_path`), named grouping (`group_by_keys`) and clipping masks (`make_clipping_mask` with full Clip Group PNG/SVG export), `stack_layout` / `place_relative`, multi-format `export` (`png`, `jpg`, `webp`, `bmp`, `tga`, `qoi`, `tif`, `svg`), `render-node` (`png`, `jpeg`, `tiff`, `exr`, `webp`, `bmp`, `tga`, `qoi`, `hdr`, `pnm`), and local `ocr`.
*   **Built-in MCP Server (`duckx-cli mcp`):** Stdio JSON-RPC 2.0 server with workspace sandboxing (`--allow-dir` / `--no-fs`), **Live AI Bridge** (`--attach` / `--live` with derived multi-agent cursors, full `--live` CLI parity including live `render-node --max-edge` and live `sockets`, off-UI-thread live `export` / `--render` / `render_node` / MCP `preview`, and live `undo`/`redo`/`checkpoint`/`rollback`/`save`), and a **Non-Vision / Local Model Mode** (`--profile compact --no-images`) featuring a 4-tool lean schema, compact delta observations, zero-token-when-clean visual-bug lint (`TEXT_OVERFLOW`, `LOW_CONTRAST`, `OCCLUDED_TEXT`, `FLOW_CROSSES_OBJECT`), a 2D `spatial` relation/occlusion graph, and a semantic ASCII `map`. See the **[CLI & MCP Guide](docs/CLI.md)**.

### ⌨️ 11. Keyboard Shortcuts

| Shortcut | Action |
|----------|--------|
| `V` `I` `T` `R` `E` `H` `P` `N` `L` `C` `M` `B` `O` | Select, Image, Text, Rect, Ellipse, Polygon, Path, Draw, Line, Code, Markdown, Bookmark, Node |
| `A` | Select Points (path edit mode) |
| `Tab` | Toggle Object / Edit mode |
| `Shift+A` | Search canvas objects and nodes to place |
| `F2` | Rename selected Frame or Node |
| `Ctrl/Cmd+Z` / `Shift+Z` / `Y` | Undo / Redo |
| `Ctrl/Cmd+N` / `O` / `S` / `Shift+S` | New / Open / Save / Save As |
| `Ctrl/Cmd+C` / `X` / `V` | Copy / Cut / Paste objects |
| `Ctrl/Cmd+Shift+V` | Paste objects at original position |
| `Ctrl/Cmd+D` / `Ctrl/Cmd+Shift+D` | Duplicate selection / Duplicate node keeping incoming wires |
| `Ctrl/Cmd+G` / `Ctrl/Cmd+Shift+G` | Group (or create Node Group) / Ungroup |
| `Ctrl/Cmd+Alt+C` / `V` | Copy / Paste style |
| `Ctrl/Cmd+0` | Reset zoom to 100% |
| `F` | Focus viewport on selection |
| `Space` | Quick Look (images) |
| `Delete` / `Backspace` / `X` | Delete |
| `Arrow` / `Ctrl+Arrow` / `Shift+Arrow` | Nudge `10px` / `1px` / `100px` |
| `Shift` / `Ctrl` / `Alt` (gestures) | Constrain square/axis or unlock aspect (`Shift`); scale content & styles on resize (`Ctrl`); draw from center or bypass snap (`Alt`) |
| `Esc` | Cancel drafts / close modals |

---

## 🛠️ Technology Stack

*   **Rust** (Edition 2024, MSRV 1.100)
*   **GPUI** — UI and Graphics windowing system from Zed Industries.
*   **Lyon & Kurbo** — 2D vector path geometry and GPU tessellation.
*   **linesweeper & i_overlay** — Curve-preserving and polygon-snapping Boolean / Pathfinder operations (`duckx-pathops`).
*   **rayon** — Parallel CPU work for the clean-room Depth of Field engine (`duckx-dof`) and the procedural noise engine (`duckx-noise`).
*   **wgpu** — GPU compute for Depth of Field and Noise (Vulkan / DX12 / Metal), with automatic CPU fallback. Set `DUCKX_DOF_GPU=off` or `DUCKX_NOISE_GPU=off` to force the CPU.
*   **resvg, cosmic-text & swash** — SVG rendering, text layout, and vector text outlines.
*   **image, exr & tiff** — Multi-format image decoding, encoding, and pixel processing (`png`, `jpg`, `webp`, `gif`, `bmp`, `ico`, `tiff`, `exr`).
*   **rten & ocrs** — Pure-Rust ONNX & legacy OCR inference (`OpenThai 2.2`, `PP-OCRv6 Tiny`, and optional `ocrs`).
*   **reqwest** — HTTP client for AI providers and GitHub release updates.
*   **windows-sys** — Low-level Windows OS window behavior integrations (Topmost PIP, Screen Eyedropper, Focus).


---

## 📥 Installation

You can install Duckx Canvas for the current user with the one-line installer. By default, it downloads `duckx-canvas-windows-x64.zip` and its matching `.sha256` from the latest GitHub release, then installs **`duckx-canvas.exe`**, **`duckx-cli.exe`**, **`assets/`**, **`built-in-plugins/`**, and the license/notice files (`LICENSE`, `THIRD_PARTY_NOTICES.md`, `THIRD_PARTY_LICENSES.md`) into `%USERPROFILE%\.duckx-canvas\bin`. That folder stays writable so the in-app updater can update the app, `duckx-cli.exe`, `built-in-plugins/`, and the bundled license/notice files. Close Duckx Canvas and any running `duckx-cli` / MCP server processes before installing over an existing copy.

### 🪟 Windows (GUI + CLI, via PowerShell or curl)
Open PowerShell and run:
```powershell
irm https://raw.githubusercontent.com/Manuree/Duckx-Canvas/main/install.ps1 | iex
```
*Or via standard cmd/git-bash using curl:*
```cmd
curl.exe -sSfL https://raw.githubusercontent.com/Manuree/Duckx-Canvas/main/install.ps1 -o install.ps1 && powershell -ExecutionPolicy Bypass -File install.ps1 && del install.ps1
```

#### CLI-Only or Pinned-Version Install (PowerShell)
If you only need `duckx-cli.exe` (downloads the lightweight `duckx-cli-windows-x64.zip` archive) or want a specific release tag:
```powershell
# CLI + MCP server only
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Manuree/Duckx-Canvas/main/install.ps1))) -CliOnly

# Pin a specific release version
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Manuree/Duckx-Canvas/main/install.ps1))) -Version v0.6.0
```

---
### 🔨 Build from Source & Package a Release

**Prerequisites:** [Rust](https://rustup.rs) (1.100+), [Git for Windows](https://git-scm.com), PowerShell 5.1+.

```powershell
git clone https://github.com/Manuree/Duckx-Canvas.git
cd Duckx-Canvas

# 1. Enable repo hooks (blocks committing icon/SVG files)
git config core.hooksPath .githooks

# 2. Fetch Tabler Icons (pinned version, not stored in the repo)
powershell -ExecutionPolicy Bypass -File scripts/fetch-icons.ps1

# 3. Run the gpui-duckx Storybook, desktop app, or headless CLI
cargo run -p gpui-duckx-story
cargo run -p duckx-app-desktop --release
cargo run -p duckx-cli -- --help

# 4. Build & package Windows release archives into dist/
#    Produces:
#      dist/duckx-canvas-windows-x64.zip (+ .sha256)  [GUI + CLI + assets + license/notices]
#      dist/duckx-cli-windows-x64.zip    (+ .sha256)  [CLI + license/notices]
powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1
```

Useful packaging flags: `-SkipBuild` (re-pack existing `target/release` binaries) and `-CliOnly` (build & pack only `duckx-cli-windows-x64.zip`). Pushing a `v*.*.*` git tag also triggers [`.github/workflows/release-windows.yml`](.github/workflows/release-windows.yml) to build and upload all four release assets to GitHub Releases automatically.

> **Reusable UI Kit (`gpui-duckx`):** Duckx Canvas's Canvas & Floating Island component library lives in [`crates/gpui-duckx`](crates/gpui-duckx/README.md) so you can reuse the same UI kit in other GPUI applications.

## 📄 License

Duckx Canvas is licensed under the **Apache License, Version 2.0** (Apache-2.0). See [`LICENSE`](LICENSE) for the full text.

Third-party components keep their own licenses; they are listed in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

---
### 🗑️ Uninstallation

Close Duckx Canvas and any running `duckx-cli` / MCP server processes first. The script removes `%USERPROFILE%\.duckx-canvas\bin` (including `duckx-canvas.exe`, `duckx-cli.exe`, and `assets/`), the Start Menu shortcut, and the User PATH entry. Settings in `%APPDATA%\Duckx\DuckxCanvas` stay on disk.

#### Windows (PowerShell):
```powershell
irm https://raw.githubusercontent.com/Manuree/Duckx-Canvas/main/uninstall.ps1 | iex
```

---

## Support

If you find Duckx-Canvas helpful, consider supporting its development:

[![ko-fi](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/kanongmanuree)

