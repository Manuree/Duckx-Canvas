---
name: gpui-duckx
description: >-
  Guide and design-system contract for building GPUI user interfaces with the
  gpui-duckx Canvas & Floating Island UI kit. Use when integrating gpui-duckx
  into a GPUI application, building or modifying Floating Island chrome and
  widgets, working on crates/gpui-duckx* or gpui-duckx-story, or verifying
  Nested Curves, Tabler icon, and theme-token compliance.
---

# gpui-duckx UI Kit

`gpui-duckx` is a reusable **Canvas & Floating Island** UI kit for GPUI built around quiet floating chrome, translucent surfaces, density profiles (`Desktop` / `Touch`), and the mathematical **Nested Curves** Frame System.

## 1. Crate Architecture

| Crate | Role | Feature Gate |
|---|---|---|
| `gpui-duckx` | Umbrella facade (`init`, `init_with`, `prelude`, `theme`, `primitives`, `desktop`, `chrome_layout`) | `desktop` (default) |
| `gpui-duckx-theme` | Platform-agnostic design tokens, Frame System math (`FrameRuleInputs`), `Density`, `ThemeCatalog`, theme JSON I/O (`kind: "duckx-theme"`) | Always enabled |
| `gpui-duckx-primitives` | Core GPUI widgets (`Frame`/`Island`, `Row`/`Column`/`Divider`, `Text`, `Icon`, `Button`, inputs incl. `Checkbox`/`VectorInput`, `Dropdown`, `ColorPicker`, overlays, floating movable/resizable `Modal` + `ModalGeometry`) | Always enabled |
| `gpui-duckx-desktop` | Desktop Canvas & Floating Island chrome (`WindowTitleBar`, `ToolDock`, `CanvasStage`, `CanvasWorkspace`, `ObjectBar`, `ContextMenu`, `SelectionOverlay`, `NodeCard`/`NodeField` + Node socket UI, `ThemeEditor`, modals) | `desktop` |
| `gpui-duckx-story` | Interactive Storybook & Theme Inspector (`cargo run -p gpui-duckx-story`) | Workspace app |

## 2. Quick Start in Any GPUI App

Add `gpui-duckx` as a dependency (enable `desktop` by default, or set `default-features = false` for tokens + primitives only):

```toml
[dependencies]
gpui-duckx = { path = "../Duckx Canvas/crates/gpui-duckx" }
```

Register filesystem assets and initialize the global `UiTheme` (which also registers the bundled `Google Sans` / `UI_FONT_FAMILY` faces from `assets/fonts/Google_Sans/` via `load_ui_fonts(cx)`) before opening windows:

```rust,no_run
use gpui::{App, IntoElement};
use gpui_duckx::prelude::*;

fn startup(cx: &mut App) {
    gpui_duckx::init(cx); // Duckx Light + Density::Desktop
    // or: gpui_duckx::init_with(cx, Theme::duckx_dark(), Density::Desktop);
}

fn floating_toolbar() -> impl IntoElement {
    Frame::floating().child(
        Frame::medium()
            .transparent()
            .row()
            .child(Button::icon_square("pointer").id("select").selected(true))
            .child(Button::icon_square("square").id("rect")),
    )
}
```

- When opening the GPUI `Application`, pass `FilesystemAssets::discover()` via `application().with_assets(assets)` (and optionally call `gpui_duckx::load_ui_fonts(cx)` before `open_window`; `init` / `init_with` also invokes it idempotently).
- Import `gpui_duckx::chrome_layout` for chrome constants (`CHROME_GAP`, `TITLE_BAR_ROW`, `title_bar_height()`, `tool_dock_width(...)`) to avoid colliding with `gpui_duckx::primitives::layout` (`Row`, `Column`, `Divider`).

## 3. Non-Negotiable Design & Engineering Rules

### Frame System & Nested Curves
- Every UI surface uses one tier:
  - `Large` (radius `18`, padding `8`, gap `8`) — window-level islands, docks, menus, popovers, modals
  - `Medium` (radius `10`, padding `4`, gap `4`) — tooltips (default), sections, cards, button/tool groups (may use `.transparent()`)
  - `Small` (radius `6`, padding `0`, gap `4` = `frame.medium.padding`) — buttons, inputs, rows, chips
  - `radius_min` (`2`) — elements smaller than `Small` (handles, progress fill, scrollbar thumb, `SocketStack`)
- **Nested Curves formula:** $R_{\text{outer}} = R_{\text{inner}} + \text{padding}_{\text{outer}}$ (`18 = 10 + 8`, `10 = 6 + 4`).
- **Global Frame System rule inputs:** Global edits customize the 4 `FrameRuleInputs` (`small.radius`, `medium.padding`, `large.padding`, `radius_min`) via `FrameTokens::from_rules` / `Theme::set_frame_rules` so `Medium`/`Large` radii auto-derive and stay shared app-wide (never per-component).
- **Gap rule:** child gap equals the containing frame's padding (inside `Small`, gap equals `frame.medium.padding`).
- **No tier skipping:** always nest `Large -> Medium -> Small`. Wrap `Small` controls inside a transparent `Frame::medium()` before placing them inside `Frame::large()`.
- **ObjectBar exception:** the `ObjectBar` shell starts at `Medium` (`Frame::medium().surface(SurfaceKind::Floating).elevation(Elevation::Floating)`), so its section groups are transparent `Frame::small()` rows and its scroll strip gap is `theme.frame.gap(FrameTier::Medium)`. Never nest `Frame::medium()` groups inside it.
- **Exemptions:** fully round circles (switch knob, slider thumb, socket dot) use half-size radii. Window-edge gutter uses `chrome_layout::CHROME_GAP` (`5px`).
- **Zero ad-hoc literals:** read colors, radii, paddings, gaps, shadows, typography sizes, and control heights from `Theme` / `Density` tokens.

### Tabler Icons & Icon-Only Buttons
- Use [Tabler Icons](https://github.com/tabler/tabler-icons) only, referenced by name via `Icon::new("name")` (default `Outline`, optional `.filled()`).
- Fetch icons locally with `powershell -ExecutionPolicy Bypass -File scripts/fetch-icons.ps1` into `assets/icons/tabler/`; never commit or vendor `.svg` icon files.
- **Button 3-tier height scale & icon-only rule:** All 5 `ButtonLayout`s (`Pill`, `IconSquare`, `Toolbar`, `ListRow`, `TabStrip`) share a unified 3-tier `ButtonSize` scale: `Small` (`22px` Desktop / `32px` Touch), `Medium` (`28px` / `38px`), and `Large` (`34px` / `44px`, default). `Button::icon_square(...)`, `Button::toolbar_icon(...)`, `Button::close()`, and any `Button` without text default their inner icon to `.fill_height()` (`IconSize::FillHeight`), sized by token padding (`control.inset_icon` / `control.inset_icon_medium` / `control.inset_icon_compact`) rather than small fixed pixel dimensions.

### Core-Agnostic Components
- Components implement `RenderOnce` with a fluent builder pattern and optional `.theme(theme)` / `.density(density)` overrides (falling back to global `UiTheme`).
- Components hold **zero application-core state or business logic** (`duckx-core` or downstream app domain). Parent views own state, wire callbacks (`on_click`, `on_change`, etc.), and dispatch commands.
- `CanvasWorkspace` paints a transparent title strip (`WindowTitleBar::drag_zone`) and a full-height `ToolDock::sidebar`. The strip centers the document name as a non-interactive Small frame (Small-button chrome, still inside the drag region) and, to the right of the dock, shows Small icon buttons for open and save (filled icons) plus a control that collapses those actions (`.on_open`, `.on_save`). A Small zoom button sits at the bottom center (`.zoom`, `.on_zoom_reset`, also Ctrl/Cmd+0). `.assets_panel` pins the Object Info / Assets column to the right edge; `.on_open_assets` shows `AssetsReopenButton` when that column is closed. Undo/redo and save-as stay as callbacks plus keyboard shortcuts (`.can_undo`, `.can_redo`, `.on_undo`, `.on_redo`, `.on_save_as`, optional `.focus`). With that focus handle, `V` calls `.on_tool("select")`, `R` calls `.on_tool("rect")`, `I` calls `.on_tool("image")`, `T` calls `.on_tool("text")`, `E` calls `.on_tool("ellipse")`, `H` calls `.on_tool("polygon")`, `P` calls `.on_tool("path")`, Enter calls `.on_confirm`, Delete and Backspace call `.on_delete`, and Escape calls `.on_escape`. `.on_files_dropped` reports a stage-local point and the dropped paths. `CanvasShape` carries `stroke`, `stroke_width`, `stroke_dashed`, and an optional `label` (`CanvasLabel`, `CanvasTextAlign`) in addition to its fill and image. `CanvasShape.image` paints a GPUI texture in the shape box; a rotated shape expects that texture already baked into the box's axis-aligned bounds. `.stage_overlay` paints a stage-local element above the selection chrome. `CanvasPointer.click_count` and `CanvasGesture::Move.click_count` report multi-clicks. `CanvasPointer.button` is `PointerButton::Primary` or `Secondary`, and the workspace reports `Secondary` from the canvas layer so a right-click on a selection still hits. `.marquee(Some(bounds))` paints a `SelectionMarquee` in stage pixels while the select tool is active. `.on_gesture_move` and `.on_gesture_up` receive `GestureKeys` (`shift`, `control` = VK_CONTROL) so a scale or rotate drag can read the legacy handle keys. Settings is the sidebar footer (`.on_settings`, `.settings_open`). The page does not store a document, history, or theme; the parent decides what the callbacks do. Active theme id is `AppConfig` (`config.json` beside the user themes folder).
- Interactive controls should support `.disabled(...)`, `.driven(...)` (where applicable), and `.force_state(Option<InteractionState>)` for Storybook verification.

### Advisor Reference (`longbridge/gpui-kit`)
- For tricky GPUI engineering problems (IME / `EntityInputHandler`, focus & keybindings, `deferred`/`anchored` overlays, virtualization, drag gestures, custom painting, window chrome), inspect `longbridge/gpui-kit` (formerly `gpui-component`) as a read-only pattern advisor.
- **Never** add `gpui-kit` or `gpui-component` to `Cargo.toml` and **never** copy-paste its visual styling, code verbatim, or icon assets.

### Lockstep Maintenance Rule
- Whenever `gpui-duckx` (`crates/gpui-duckx*`) changes—new or modified components, builder APIs, `prelude` exports, feature flags, Frame/token rules, or verification commands—update this `SKILL.md` and [`references/components.md`](./references/components.md) **in the same change**.

## 4. Workflow for Adding or Updating Components

1. Implement or update the component in `gpui-duckx-primitives` (shared widget) or `gpui-duckx-desktop` (desktop Floating Island / chrome), using `Theme` + `FrameTier` + `Density` tokens only.
2. Re-export new public types in `crates/gpui-duckx/src/lib.rs` (both crate root and `prelude`, under `#[cfg(feature = "desktop")]` if desktop-only).
3. Add or update its story in `crates/gpui-duckx-story` (covering all `InteractionState`s, Light/Dark presets, and Desktop/Touch density).
4. Update `.agents/skills/gpui-duckx/SKILL.md` and `.agents/skills/gpui-duckx/references/components.md` in lockstep.

## 5. Verification

Run from the `gpui-duckx` workspace root:

```powershell
cargo test --workspace
cargo check --workspace --all-targets
cargo check -p gpui-duckx --no-default-features
cargo run -p gpui-duckx-story
```

## 6. Component & Token API Reference

See [`references/components.md`](./references/components.md) for the complete catalog of re-exports, constructors, and builder signatures.
