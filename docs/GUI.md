# Duckx Canvas — Desktop (GUI) User Guide

> Looking for headless automation, CI rendering, or the MCP server? See the **[CLI & MCP Guide](CLI.md)**.

**Duckx Canvas** is a native, GPU-accelerated infinite canvas and graphic editor built with Rust and GPUI. It follows a **Floating Island** UI design so the canvas stays unobstructed while tools, property bars, and dialogs float cleanly above your work.

---

## Table of Contents

- [1. Installation & Setup](#1-installation--setup)
- [2. Workspace Overview & Navigation](#2-workspace-overview--navigation)
- [3. Creating, Selecting & Transforming Objects](#3-creating-selecting--transforming-objects)
- [4. Canvas Objects & Tools](#4-canvas-objects--tools)
- [5. Node-Based Compositing & Object Sockets](#5-node-based-compositing--object-sockets)
- [6. AI Providers & AI Translate](#6-ai-providers--ai-translate)
- [7. Settings & Themes](#7-settings--themes)
- [8. Keyboard & Pointer Shortcuts](#8-keyboard--pointer-shortcuts)
- [9. Platform Notes & Environment Variables](#9-platform-notes--environment-variables)

---

## 1. Installation & Setup

### Windows Installer

Open PowerShell and run the one-line per-user installer:

```powershell
irm https://raw.githubusercontent.com/Manuree/Duckx-Canvas/main/install.ps1 | iex
```

The installer downloads `duckx-canvas-windows-x64.zip` and its `.sha256` checksum from GitHub Releases, verifies the archive, extracts `duckx-canvas.exe`, `assets/`, `built-in-plugins/`, `duckx-cli.exe`, and the license/notice files (`LICENSE`, `THIRD_PARTY_NOTICES.md`, `THIRD_PARTY_LICENSES.md`) into `%USERPROFILE%\.duckx-canvas\bin`, adds that directory to your User `PATH`, and creates a Start Menu shortcut (`Duckx Canvas`). Close Duckx Canvas and any running `duckx-cli` (such as an MCP server) before reinstalling or uninstalling.

For custom, pinned-version, or offline installs, download `install.ps1` and pass parameters:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1 -Version v0.6.0
powershell -ExecutionPolicy Bypass -File install.ps1 -InstallDir "D:\Tools\DuckxCanvas"
powershell -ExecutionPolicy Bypass -File install.ps1 -ZipPath ".\duckx-canvas-windows-x64.zip" -ChecksumPath ".\duckx-canvas-windows-x64.zip.sha256"
```

### Build from Source

**Prerequisites:** Rust 1.100+, Git for Windows, PowerShell 5.1+.

```powershell
git clone https://github.com/Manuree/Duckx-Canvas.git
cd Duckx-Canvas

# Enable repo hooks (prevents committing fetched icon/SVG files)
git config core.hooksPath .githooks

# Fetch Tabler Icons into assets/icons/tabler/
powershell -ExecutionPolicy Bypass -File scripts/fetch-icons.ps1

# Run the desktop application
cargo run -p duckx-app-desktop --release
```

### Launching with a Document

The desktop binary (`duckx-canvas`) accepts a single optional `.duckx` file path argument to open directly on startup (no CLI flags are parsed by the GUI binary):

```powershell
duckx-canvas path\to\board.duckx
```

### Settings & User Data Locations

User preferences, custom themes, color palettes, AI provider configs, Python add-ons (`plugins/`), managed Python runtime (`runtime/`), style presets, custom SVG/PNG libraries, cached OCR/AI models (`models/`), and crash-recovery files are stored locally:

| Platform | Configuration & Data Directory |
|---|---|
| **Windows** | `%APPDATA%\Duckx\DuckxCanvas\` |
| **macOS** | `~/Library/Application Support/Duckx/DuckxCanvas/` |
| **Linux / Unix** | `$XDG_CONFIG_HOME/duckx/duckx-canvas/` (or `~/.config/duckx/duckx-canvas/`) |

### Updates & Uninstallation

- **In-app updates:** Open **Settings → About** and click **Check for Updates** to check GitHub Releases, download the archive, swap the binary, and relaunch. Set `DUCKX_NO_UPDATE_CHECK=1` to disable the automatic startup check.
- **Uninstall (Windows):** Close Duckx Canvas first, then run:
  ```powershell
  irm https://raw.githubusercontent.com/Manuree/Duckx-Canvas/main/uninstall.ps1 | iex
  ```
  This removes `%USERPROFILE%\.duckx-canvas\bin`, the Start Menu shortcut, and the User `PATH` entry while keeping your settings and custom libraries in `%APPDATA%\Duckx\DuckxCanvas\`.

---

## 2. Workspace Overview & Navigation

### Floating Island Chrome

- **Top Document Bar:** New, Open, Save, and Save As actions, active filename display, and optional recent-files pills (configurable in **Settings → Canvas**).
- **Left Sidebar Tool Dock:** Primary creation tools (`Select`, `Image`, `Text`, `Shapes`, `Path`, `Draw`, `Line`, `Document`, `Node`, `Bookmark`, `Utility`) and **Settings** at the bottom.
- **Contextual ObjectBar:** Floats near your selection (or docks at the top for **Node**, **Frame**, and **Draw** tools) with compact icon-led controls, style presets, stroke/fill popovers, and a **Pull Socket** button on socket-capable objects.
- **Bottom-Left Controls:** Numeric `[W] lock [H]` dimension editor for single-selected resizable objects, plus the **Align & Distribute** popover.
- **Bottom-Center Zoom & Snap:** Current zoom percentage pill (click to reset to `100%`) and **Snap** settings popover.
- **Right-Edge Assets Panel:** Collapsible sidebar with an **Object Info** summary card at the top and four asset tabs (`Assets`, `SVG`, `PNG`, `Emoji`).
- **Bottom-Right Process Manager:** Expandable tray displaying progress for background tasks (file I/O, image import, OCR, AI translation, node graph processing) with cancel/dismiss controls.

### Navigating the Canvas

- **Pan:** Middle-mouse drag anywhere on the canvas (starting a middle-mouse drag over a **Scheduled Tasks** timeline pans that timeline horizontally).
- **Zoom at cursor:** Mouse wheel. When hovering scrollable cards (**Code**, **Markdown**, **Scheduled Tasks**, **Copy Files**, **Comic Grid**), the wheel scrolls the card's content first; hold `Ctrl` with the wheel to zoom the canvas instead.
- **Reset zoom (`100%`):** Press `Ctrl+0` (`Cmd+0`) or click the bottom-center zoom pill.
- **Focus (`F`):** Zoom-fits the current selection to 80% of the viewport; press `F` with nothing selected to zoom back out to 20%.

### Working with `.duckx` Files & Imports

- **Portable `.duckx` v3 format:** Stores canvas objects, node graphs, embedded images, local fonts, and metadata in one zip package. Version-2 files still open; saving writes v3.
- **New / Open / Save:** Use the top bar or `Ctrl+N`, `Ctrl+O`, `Ctrl+S`, `Ctrl+Shift+S`. The New and Open modals include your Recent Files list.
- **Legacy v4 import:** Opening a legacy `.duckx` file loads it as `<name> (Legacy)` and prompts you to save it in v3 format.
- **Version-2 files:** Opening a v2 `.duckx` loads it without changing the file on disk. Save writes v3 over that path; use Save As to keep the original v2 file.
- **Crash-recovery autosave:** Saves recovery state in the background every **30 seconds**. Pending recovery files appear in the New Document modal if the app exits unexpectedly.
- **Drag-and-drop onto canvas:**
  - `.duckx` — opens the document (prompting if you have unsaved changes).
  - **Raster images** (`png`, `jpg`/`jpeg`, `gif`, `webp`, `bmp`, `ico`, `tiff`, `exr`) — imported asynchronously onto the canvas.
  - `.svg` — places a vector SVG object.
  - `.md` / `.markdown` — places a Markdown card (up to 512 KB).
  - **Source / text files** — places a Code Block card with auto-detected syntax language (up to 512 KB).

---

## 3. Creating, Selecting & Transforming Objects

### Box-Draw & Click-to-Place Creation

- **Box-Draw objects** (**Rectangle**, **Ellipse**, **Polygon**, **Text**, **Code**, **Markdown**, **Todo List**, **Scheduled Tasks**, **ASCII Artboard**, **Comic Grid**, **Copy Files**, and **Frame**):
  - Click and drag to draw the bounds (shown with a dashed preview).
  - Plain click without dragging places the object at its default size.
  - Hold `Shift` to constrain to a square; hold `Alt` to expand from the center.
  - Press `Esc` to cancel the draft; completing placement automatically returns to the **Select** (`V`) tool.
- **Line / Arrow:** Drag from start to end point (`Shift` snaps the line angle).
- **Click-to-Place:** **Bookmark** and **Nodes** place directly where you click.

### Selection, Key Object & Duplication

- **Extend / toggle selection:** `Shift+Click` an object or `Shift+Drag` a marquee box.
- **Key Object alignment:** When multiple objects are selected, click one of the already-selected objects to designate it as the **Key Object** used by Align & Distribute.
- **Duplicate-drag:** Hold `Alt` while dragging selected object(s) to drag out a duplicate copy.
- **Layered `Esc`:** Dismisses open modals/popovers first, then cancels an active drag/draft, exits Edit Mode, clears Key Object, clears selection, exits Group isolation, and finally returns to the **Select** tool.

### Frame-Only vs. Proportional Resize

- **Handles:** Corner handles preserve aspect ratio by default (hold `Shift` to unlock free aspect); edge handles resize one axis with the opposite edge pinned.
- **Default resize (no `Ctrl`):** Resizes **only the outer frame/bounds**. Content and style metrics (`font_size`, `padding`, `stroke_width`, `corner_radius`) stay fixed while text/cards reflow cleanly inside the new bounds.
- **Proportional scale (`Ctrl` + drag):** Hold `Ctrl` while dragging a handle to proportionally scale scalable content and style parameters from the gesture-start baseline. Releasing `Ctrl` mid-drag reverts scaling back to frame-only bounds.

### Nudge & Snapping

- **Arrow-key nudge:** `Arrow` moves selected objects (or selected path anchor points in Edit Mode) by **10 px** in screen space; `Ctrl+Arrow` moves **1 px**; `Shift+Arrow` moves **100 px**.
- **Snapping & Smart Guides:** Click the **Snap** button next to the bottom-center zoom pill to toggle master **Snap**, **Smart Guides**, **Snap to Point**, and **Snap to Grid** (Smart Guides and Snap to Point are on by default). Hold `Alt` during any drag to temporarily bypass snapping.

### Z-Order, Styles, Color Picker & Embedded Links

- **Z-Order:** Right-click selected object(s) → **Arrange / Z-Order** → **Bring to Front**, **Bring Forward**, **Send Backward**, or **Send to Back**.
- **Style Presets & Style Clipboard:** Save, apply, or delete reusable presets per object family (Shape, Text, Line) from the ObjectBar preset shelf. Use `Ctrl+Alt+C` / `Ctrl+Alt+V` to copy and paste styles between objects, or right-click → **Select Same Style** to select all matching objects or cycle through individual matches.
- **Color Picker:** Supports solid colors and multi-stop linear gradients, hex input/copy, transparency toggle, built-in and persisted custom palettes, plus a global **Screen Eyedropper** (Windows). Selecting a visible stroke color when stroke width is `0` automatically sets a default stroke width (`2.0`).
- **Embedded Hyperlinks:** Supported single-selected objects expose a **Link** popover button in their ObjectBar to attach or clear a URL. Hovering an object with a link displays a clickable **Go to link** badge.

---

## 4. Canvas Objects & Tools

### Shapes & Vector Paths

- **Shapes (`Shapes` submenu):** **Rectangle** (`R`, adjustable corner radius and dashed stroke), **Ellipse** (`E`), and **Polygon** (`H`, opens a side-count selector after placement).
- **Lines & Arrows (`Line` submenu):** **Line** (`L`) and **Arrow** with draggable endpoints, stroke color/width/dash options, and independent start/end arrowheads with configurable size ratio.
- **Freehand Draw (`N`):** Opens the Draw ObjectBar with **Pen** and **Eraser** modes plus stroke color, width, and dash controls.
- **Bezier Path (`P`):** Click to place anchor points and drag for Bezier handles; press `Enter` to confirm the path. Selecting an existing Path and pressing `P` or `Tab` enters Edit Mode.

### Vector Path Editing & Pathfinder

Press **`Tab`** (or click **Edit Path** in the Path ObjectBar) to switch between **Object Mode** and **Edit Mode (`EditPath`)**:

- **Select Points (`A`):** Click or marquee-select anchor points, drag anchors and Bezier control handles, nudge with arrow keys, or delete points with `Delete` / `Backspace` / `X`.
- **Point Tools popover:** **Add Line**, **Add Point**, **Delete Point**.
- **Reshape popover:** **Round Corner** with interactive corner radius adjustment.
- **Path Layers modal (`stack-2` button):** Floating panel listing subpaths/contours inside single and compound paths.
- **Compound Paths & Fill Rules:** Select 2+ paths to **Make compound path** (or **Release compound path**), and toggle between **EvenOdd** and **NonZero** fill rules.
- **Pathfinder / Boolean Operations** (available in the Path ObjectBar and right-click menu when 2+ paths are selected):
  - Primary actions: **Unite**, **Subtract**, **Intersect**, **Exclude**, **Divide**
  - More menu: **Trim**, **Merge**, **Crop**
  - **Outline Stroke:** Converts stroked paths into filled vector outlines.

### Text & Document Blocks

- **Text (`T`):** Double-click (or edit directly on canvas) for inline rich text editing. Its ObjectBar provides:
  - **Character popover:** Font family (with favorites), font weight, font size, italic toggle, letter spacing, kerning, and text alignment.
  - **Appearance popover:** Background fill, stroke, dash, and corner radius.
  - **Bounding Fit:** Shrinks or fits the box bounds to the text content.
  - **Create Outline:** Converts text glyphs into editable vector `Path` geometry.
  - **AI Translate:** Opens the translation dialog (see [Section 6](#6-ai-providers--ai-translate)).
- **Code Block (`C`):** Syntax-highlighted scrollable code card with editable filename, language selector, light/dark card theme toggle, and font size control.
- **Markdown (`M`):** Editable/previewable Markdown document card with filename, formatting toolbar (headings, bold, italic, links, etc.), and theme toggle.

### Images, SVG & Emoji (+ Assets Panel)

- **Image (`I`):** Click to pick one or more images (multiple images lay out automatically), paste from clipboard, or drag-and-drop onto the canvas.
- **SVG:** Drag-and-drop `.svg` files or place from the **Assets → SVG** tab. The SVG ObjectBar includes color tinting and a **Preserve Colors** toggle.
- **Assets Panel (right sidebar):**
  - **Assets:** Lists every Image, SVG, Code Block, and Markdown card in the current document; clicking focuses and cycles through shared image instances.
  - **SVG:** Reads your user SVG folder (`<config>/svg/`) with folder grouping, search, recent items, and click/drag-to-place.
  - **PNG:** Reads your user PNG folder (`<config>/png/`) with search and a built-in **Microsoft Fluent Emoji 3D** pack installer.
  - **Emoji:** Searchable emoji picker supporting click-to-place and drag-and-drop.

### Image Workflow Tools

Available from the Image ObjectBar and right-click menu:

- **Opacity:** Numeric `0–100%` control in the ObjectBar.
- **Crop Image:** Opens a dedicated crop modal (`Crop` creates a cropped copy; `Crop Here` replaces the original in-place).
- **Flip Horizontal / Vertical:** Works on single or multiple selected images.
- **Extract Text (OCR):** Runs local offline OCR via `ocrs` (downloads `.rten` models into your config directory on first use) and places the extracted text as a new **Text** object below the image.
- **Bento Grid:** Select 2+ images to arrange them into preset Bento layouts (spacing controlled by **Bento Auto-Layout Gap** in **Settings → Canvas**).
- **Rectangle from Bounds:** Generates a padded Path rectangle matching the image's bounding box.
- **Quick Look (`Space`):** Press `Space` with one image selected to toggle a full-window preview overlay (`Space`, `Esc`, or clicking outside closes it).
- **Picture-in-Picture (PIP):** Opens an image in a floating reference window with **Lock** (click-through), **Reset**, and **Close All PIPs**.
- **Copy Image & Save To…:** Copy pixels to the system clipboard or export as `png`, `jpg`/`jpeg`, `tif`/`tiff`, `exr`, `webp`, `bmp`, `gif`, or `ico`.
- **Rasterize:** Available in the context menu to composite selected images, vector shapes, text, comic grids, or clip groups into a new bitmap object (hold `Shift` to replace the selection in-place).

### Frames, Groups & Clipping Masks

- **Frame (`Utility → Frame`):** Named container backdrop (`F2` to rename) with fill, stroke, dash, and corner radius.
  - **Frame Sync:** Use **Append** in the Frame toolbar to browse another `.duckx` file and import selected frames via a checklist modal. Selected linked frames expose **Update from** (pull changes from the source `.duckx`) and **Update to** (push changes back to the source `.duckx`).
- **Groups (`Ctrl+G` / `Ctrl+Shift+G`):** Group 2+ objects together. Double-click a Group to enter **Isolation Mode** (shown with a top breadcrumb bar); double-click empty canvas or press `Esc` to exit. Open the **Group Layers** floating modal (`stack-2` button) to inspect and reorder items inside.
- **Clipping Masks:** Stack a Path object above target content, select them, and right-click → **Make Clipping Mask** to create a Clip Group. Press **`Tab`** on a selected Clip Group to edit its mask path, or right-click → **Release Clipping Mask** to unpack it.

### Utility Objects

- **Bookmark (`B`):** Click on the canvas to drop a color-coded navigation marker, then jump between bookmarks from the sidebar Bookmark flyout list.
- **Todo List:** Interactive checklist card with editable title, tasks, checkboxes, task details, drag-to-reorder tasks, and context-menu **Copy Data / Paste Data**.
- **Scheduled Tasks:** Gantt/timeline planning card with draggable and resizable task bars, granularity/view selector, color picker, scrollbar, and horizontal middle-mouse pan.
- **ASCII Artboard:** Character-grid drawing board with a dedicated **EditAscii** mode featuring `Select`, `Pen`, `Eraser`, `Eyedropper`, `Line`, `Rect`, `FillRect`, `Bucket`, `Text`, `Table`, `Tree`, and `Pan` tools, light/heavy/double box-drawing styles, and a floating **Character Picker**.
- **Comic Grid:** Multi-panel manga/comic layout card with preset grids and **EditComicGrid** mode (`Knife` panel splitting, draggable gutter seams, per-panel image picking/panning/zooming, and `Ctrl+C` panel image copy).
- **Copy Files:** File-sync/copy widget (`FROM → TO`) with folder scan, preview filtering, and a full **Open Copy Files… / Start Copy** modal (plus TortoiseSVN context actions on Windows).

---

## 5. Node-Based Compositing & Object Sockets

Duckx Canvas embeds a live, topologically evaluated node graph directly onto the infinite canvas—including **Object Sockets** that bridge regular canvas objects with processing nodes.

### Placing, Wiring & Managing Nodes

- **Placing nodes:**
  - Press **`O`** (Node tool) to open the top-docked Node toolbar with **Pull Socket** and 5 category popovers, pick a node, and click the canvas.
  - Or press **`Shift+A`** to search any canvas tool or node kind and place it immediately.
  - **Wire Place Picker:** While dragging/carrying a wire, click empty canvas to pick from compatible nodes and auto-wire on placement.
- **Connecting & editing wires:**
  - Drag from an output socket dot to a compatible input socket dot. Multi-input sockets (rendered as squares, e.g. `Sum`) accept multiple incoming connections.
  - **Object Sockets (`Pull Socket`):** Canvas objects (`Path`, `Draw`, `Line`, `ComicGrid`, `Image`, `Text`, `Svg`, and `Group`) expose an `Object` output socket. Click the **Pull Socket** (plug) button in the object's ObjectBar (or in the Node toolbar) to pull a wire from that object into nodes like **`Rasterize`** or a **`Node Group`**. You can also wire an `Output Image` node's `RGBA` output into an `Image` object's `RGBA` input to live-update the canvas image.
  - **Cut wires:** Left-click a hovered wire, or **Right-click drag** across empty canvas to slash through wires.
  - **Rewire & splice:** Drag a connected input socket to move its wire elsewhere, or drag a node onto an existing wire to splice it inline.
  - **Duplicate with Wire (`Ctrl+Shift+D`):** Duplicates the selected node and lets you click to place it while preserving incoming wire connections.
  - **Pin as HUD:** Pin any node card (such as `Output Image`) so it stays floating on screen while you pan or zoom around the board.
  - **Node Groups (`Ctrl+G`):** Select 2+ nodes and press `Ctrl+G` to collapse them into a `Node Group` with `Group Input` and `Group Output` ports. Double-click to edit internals, and use **Group Interface…** to add or configure exposed ports.
  - **Resizing & resetting:** Drag node edge grips to resize width (and height on `Output Image`); hold `Ctrl` to scale `content_scale`. Press `F2` to rename a node, right-click any parameter to **Disconnect** or **Reset to Default**, or right-click the node header to **Reset All Parameters**.

### Built-in Node Catalog (26 Nodes)

| Category | Nodes |
|---|---|
| **Input / Output (6)** | `Output Image`, `Value`, `Output`, `Image Input`, `Blank`, `RGB` |
| **Image Processing (13)** | `Invert`, `Levels`, `Channels` (split/combine RGBA + up to 8 custom alpha channels), `HSL`, `Threshold`, `Chroma Key`, `Filters` (Gaussian Blur, Box Blur, Sharpen, Emboss, Sobel, Laplace, Edge Detect), `Resize Image`, `Blending Effect`, `Mix`, `Transform`, `Depth of Field`, `Rasterize` |
| **Path (2)** | `Create Outline`, `Fill & Stroke` |
| **Math (3)** | `Math`, `VectorXY` (Separate / Combine), `Sum` (multi-input) |
| **Utilities (2)** | `Logic`, `Node Group` |

### `Output Image` Preview, Place & Auto Save

- **Process & Auto Process:** Click the play icon (**Process**) to bake the graph, or open **Auto Process** to toggle automatic re-evaluation with a configurable debounce delay (`0–5000 ms`).
- **Preview Resolution:** Switch between `100%`, `75%`, `50%`, `25%`, or a custom **Width (Long Edge)** (`16–8192 px`) for responsive previews.
- **Place:** Click the photo icon to arm a preview ghost and drop the full-resolution baked output onto the canvas as a standalone `Image` object.
- **Save & Auto Save:** Choose an output file path in `PNG`, `JPEG`, `TIFF`, `EXR`, `WebP`, or `BMP`, and optionally enable **Auto Save** to write full-resolution output automatically after each process.

---

## 6. AI Providers & AI Translate

### Configuring Providers (**Settings → AI Providers**)

Duckx Canvas supports local-first and cloud OpenAI-compatible providers:

- **Built-in profiles:** **Bionic LMStudio** (default local endpoint on port `1234`), **Ollama** (local endpoint on port `11434`), **OpenAI-compatible**, and **OpenRouter**.
- **Custom providers:** Add your own named provider profiles.
- **Per-provider options:** Server URL, API key (masked input or environment variable), live **Test Connection** & model list fetching, model selection, streaming toggle, max tokens, request timeout, retry count, Ollama context size / think toggle, and OpenRouter App Name / Referer headers.

### Translating Text on the Canvas

1. Select one or more **Text** objects and click **Translate** in the ObjectBar (or right-click → **Translate Text…**).
2. Choose **Source Language** (`Auto-detect` or a specific language) and **Target Language** (with a quick Swap button), plus an optional per-provider model override.
3. Start translation—the job runs asynchronously in the **Process Manager** tray and places the translated Text object(s) directly below the originals in a single undoable step.

---

## 7. Settings & Themes

Open **Settings** from the bottom of the Left Sidebar Tool Dock. The draggable/resizable Settings window has **5 tabs**:

1. **Appearance:**
   - Switch between 4 built-in themes: **`Duckx Light`**, **`Duckx Dark`**, **`Duckx Dark Deep`**, and **`Catppuccin Mocha`**.
   - Create, duplicate, rename, delete, import, or export custom themes in `<config>/themes/`, or open the themes folder directly.
   - Live-edit tokens across 6 sections: **Overview** (Light/Dark base, accent color), **Surfaces**, **Controls**, **Canvas & Nodes**, **Shadows**, and **Frame** (Nested Curves Frame System radii, paddings, and gaps following $R_{\text{outer}} = R_{\text{inner}} + \text{padding}$).
2. **Canvas:**
   - **Show workspace grid** (on/off)
   - **Snap objects to grid** (on/off)
   - **Show recent files in top bar** (on/off)
   - **Bento Auto-Layout Gap** (`0–64 px`)
3. **AI Providers:** Manage local and cloud AI endpoints and defaults.
4. **Shortcuts:** Built-in quick-reference summary card.
5. **About:** Application version, repository link, and **Check for Updates / Update**.

---

## 8. Keyboard & Pointer Shortcuts

### Tools & Quick Actions

| Shortcut | Action |
|---|---|
| `V` | Select |
| `I` | Image |
| `T` | Text |
| `R` | Rectangle |
| `E` | Ellipse |
| `H` | Polygon |
| `P` | Path (Bezier Pen / enter Edit Mode) |
| `N` | Draw (freehand Pen / Eraser) |
| `L` | Line |
| `C` | Code Block |
| `M` | Markdown |
| `B` | Bookmark |
| `O` | Node tool |
| `Shift+A` | Open Place Search (canvas objects & nodes) |
| `A` | Select Points (inside `EditPath` mode) |
| `Tab` | Toggle Object Mode / Edit Mode on selected Path or Clip Mask |
| `Space` | Toggle Quick Look preview on a single selected Image |
| `F2` | Rename selected Frame or Node |
| `Enter` | Confirm active Pen draft or pending Frame Append |
| `Esc` | Dismiss modal/popover → cancel draft → exit Edit/Isolation mode → clear selection → Select tool |

### Navigation, Document & Editing

| Shortcut | Action |
|---|---|
| `Mouse Wheel` | Zoom at cursor (`Ctrl+Wheel` zooms over scrollable cards) |
| `Middle-Mouse Drag` | Pan canvas (or pan Scheduled Tasks timeline horizontally) |
| `Ctrl/Cmd+0` | Reset zoom to `100%` |
| `F` | Zoom-fit selection (`80%`), or zoom out (`20%`) when nothing is selected |
| `Ctrl/Cmd+N` / `O` / `S` / `Shift+S` | New / Open / Save / Save As |
| `Ctrl/Cmd+Z` | Undo |
| `Ctrl/Cmd+Shift+Z` or `Ctrl/Cmd+Y` | Redo |
| `Ctrl/Cmd+C` / `X` / `V` | Copy / Cut / Paste |
| `Ctrl/Cmd+Shift+V` | Paste in Place |
| `Ctrl/Cmd+D` | Duplicate selection |
| `Ctrl/Cmd+Shift+D` | Duplicate Node keeping incoming wires |
| `Ctrl/Cmd+Alt+C` / `Ctrl/Cmd+Alt+V` | Copy Style / Paste Style |
| `Ctrl/Cmd+G` / `Ctrl/Cmd+Shift+G` | Group (or create Node Group) / Ungroup |
| `Delete` / `Backspace` / `X` | Delete selection, path points, ASCII selection, or comic cut |
| `Arrow` / `Ctrl+Arrow` / `Shift+Arrow` | Nudge `10 px` / `1 px` / `100 px` |

### Pointer Modifiers

| Gesture | Behavior |
|---|---|
| `Shift+Click` / `Shift+Drag` | Toggle or extend selection |
| `Shift` (while box-drawing) | Constrain to square (or snap angle on Line/Arrow) |
| `Shift` (while resizing) | Unlock aspect ratio on corner handles |
| `Ctrl` (while resizing) | Scale content & style parameters proportionally from gesture start |
| `Alt` (while box-drawing / dragging) | Expand draft from center / temporarily bypass snapping |
| `Alt+Drag` (on selected object) | Duplicate-drag object(s) |
| `Double-click` (Group / Node Group) | Enter group isolation mode (`Double-click` canvas or `Esc` exits) |
| `Click` selected item (multi-selection) | Set as **Key Object** for Align & Distribute |
| `Right-click Drag` (empty canvas) | Slash-cut Node Graph wires |

---

## 9. Platform Notes & Environment Variables

### Windows-Only Features

- **TortoiseSVN integration (Copy Files):** Cleanup, Update, Commit, and Show Log invoke `TortoiseProc.exe` on Windows.
- **Picture-in-Picture (PIP) native window chrome:** Always-on-top, true click-through lock (`WS_EX_TRANSPARENT`), live OS drag/resize, and multi-monitor clamping use Win32 APIs (other platforms open standard GPUI windows).
- **Screen Eyedropper:** Global pixel sampling across displays uses Win32 GDI.
- **Infinite-scrub numeric inputs:** Cursor wrapping while drag-scrubbing numbers is Windows-only.
- **Installer scripts:** `install.ps1` and `uninstall.ps1` target Windows PowerShell.

### Environment Variables

| Variable | Values & Effect |
|---|---|
| `DUCKX_DOF_GPU` | `off` forces CPU evaluation for the **Depth of Field** node; `software` allows software GPU adapters. |
| `DUCKX_NO_UPDATE_CHECK` | Disables the automatic GitHub Releases update check on startup. |
