# PRODUCT

## 1. What is Duckx Canvas
Duckx Canvas is an infinite canvas for placing many kinds of objects — images, text, code,
shapes, nodes, and utility tools — then editing, organizing, and linking them in one place.
Fast, lightweight, and local-first.

## 2. Target Users
- **Creators / Artists** — image references, moodboards, comic layouts
- **Developers** — code snippets, markdown notes, ASCII diagrams, task planning on one board
- **Power users** — a thinking/organizing space faster than web-based whiteboards

## 3. Product Principles
1. **Canvas-first** — the board is the hero; UI floats above it and stays quiet by default
2. **Always fast** — pan/zoom/transform stay smooth with thousands of objects
3. **Local-first** — fully functional offline; cloud features are optional, never required
4. **One portable file** — everything lives in a single `.duckx` file
5. **Native, not web** — no Electron or browser runtime
6. **Minimal over convenient** — hide controls until needed, even if it costs an extra click

## 4. Features

### Objects
- **Image** — Crop, Flip, Picture-in-Picture, Quick Look, OCR, Bento Grid
- **Text** — Text style, shape-like border & background, Text-to-Vector Outline, AI Translation
- **Shape** — Rectangle, Ellipse, Polygon, Line, Arrow
- **Vector Path** — Object/Edit mode, Compound paths & Holes, Boolean / Pathfinder operations (`duckx-pathops`), Draw tool
- **Document Blocks** — Code file, Markdown, Text Block
  (imported text over 128 lines becomes a Text Block automatically)
- **SVG & Emoji** — place from the Assets panel or drop files onto the canvas
- **Groups & Clipping Masks** — persistent multi-object `Group`s (`Ctrl+G`), double-click isolation editing, and vector Clipping Masks
- **Snapping & Smart Guides** — tight-bounds edge, center, anchor, and grid snapping (`Alt` bypasses snap)
- **Bookmark** — place bookmarks and jump between them
- **Link** — visual connection between objects, plus attached hyperlinks

### Utility Tools
Frame, Todo List, Scheduled Task, ASCII Artboard, Comic Grid, Copy Files, Table *(planned)*

### Node System *(redesigned)*
Any object can take part in the node graph — not only dedicated node objects.
- **Object sockets** — each object kind exposes typed inputs/outputs
  (e.g. Text: output `text`, `color`; input `text`. Image: output `image`, `width`, `height`; input `image`)
- **Processing nodes** — Math, Logic, Image filters, Vector & Style processing; these are ordinary objects using the same socket system
- **Hidden sockets by default** — no socket is drawn until a connection exists:
  1. Select a source object → run **Connect Output** (context menu / shortcut)
  2. Pick an output socket from a popup
  3. Drag onto the target object → a popup lists only compatible input sockets
  4. Pick one → the connection is created; only connected sockets are shown on both ends
- **Driven properties** — a property fed by a connection overrides the object's own value and is marked as driven in the UI

Settled for the data model:
- Socket sets are fixed per object kind. Users do not add sockets.
- Chains are allowed (A → B → C). `node.connect` rejects a type mismatch or a cycle when the wire is created.
- Core stores every connection. Drawing a wire is a UI choice; sockets stay hidden until a later UI slice turns `get_socket()` on.
- Editing a driven property is blocked. After an explicit disconnect, evaluation falls back to the stored value.
- History records connect and disconnect only, never an evaluated result.

### AI Providers
- **Local** — Bionic LMStudio (default), Ollama
- **Cloud & Custom** — OpenAI-compatible, OpenRouter, and custom named provider profiles (with API key or env-var support)

### Appearance
- **Floating Island** — toolbars, panels, and menus float above the canvas
- **Round** — one customizable Frame System (Large 18/8 · Medium 10/4 · Small 6 · min 2) following R_outer = R_inner + padding; see `DESIGN.md` §3
- **Theme** — Duckx Light, Duckx Dark, Duckx Dark Deep, Catppuccin Mocha, fully customizable

### System
- **`.duckx` format** — zip package containing canvas, assets, and fonts
- **`duckx-cli`** — headless CLI for `.duckx` v2 inspection, export, node-graph evaluation, command batches, and OCR
- **Global Eyedropper**, **Undo/Redo**, **Find**, **Style Clipboard**

## 5. Platforms
- **Desktop (Windows)** — first target
- **macOS / Linux** — later (supported by GPUI)
- **Tablet / Mobile** — future; the hidden-socket popup flow is touch-friendly by design

## 6. Non-Goals
- Real-time multi-user collaboration (not in v1)
- Cloud sync service
- A full Photoshop / Illustrator replacement — focus is organizing and light editing
