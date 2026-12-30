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
| `gpui-duckx-theme` | Platform-agnostic design tokens (`Motion`, `MotionDuration`), Frame System math (`FrameRuleInputs`), `Density`, `ThemeCatalog`, `ThemeOverrides` (`theme_overrides.json` per-theme diff cache), `AppConfig` (`config.json` incl. `GridStyle`, `MotionPreference`, `camera_smoothness`, `show_node_wires`), `UserColorPalette` (`color_palette.json` + built-in palette guards), theme JSON I/O (`kind: "duckx-theme"`) | Always enabled |
| `gpui-duckx-primitives` | Core GPUI widgets (`Frame`/`Island`, `Row`/`Column`/`Divider`, `Scrollbar`, `ScrollEdgeFade`, `Text`, `Icon`, `Button`, inputs incl. `Checkbox`/`VectorInput`/`Slider` with `.track_gradient` (full-saturation spectrum rail, no progress fill) / `.bipolar`, `CurveEditor`/`CurveHistogram`, `ColorWheel`, `Dropdown`, `Combobox` (`uniform_list`-virtualized with `.on_toggle_favorite` star support), `ColorPicker` (Solid, Linear, and opt-in Radial gradients via `.allow_radial_gradient(bool)`) with a Windows screen eyedropper beside the hex copy button plus immutable Built-in vs. add/remove Custom palettes, `Popover`, `Submenu`, overlays incl. `ProgressBar::indeterminate`, floating movable/resizable `Modal` + `ModalGeometry`, centered message `Dialog` (`DialogButton` roles, keyboard focus trap) over the shared `ModalBackdrop`; `.leading(el)` sits at the start of the footer row and `.action(el)` stays at the end) and Motion foundation (`motion`: `SpringPreset`, `SlideDirection`, easing curves, `enter_animation`, `exit_animation`, `synced_loop_animation`, `with_enter_motion`, OS reduced-motion sync) | Always enabled |
| `gpui-duckx-desktop` | Desktop Canvas & Floating Island chrome (`WindowTitleBar`, `ToolDock`, `CanvasStage`, `CanvasDocument`, `CanvasWorkspace`, `ObjectBar`/`ObjectBarFollow`/`ObjectBarItem`, `FlowPortDots`/`FlowPointerPin`/`FlowLabelChip`, `ProcessManager`, `ContextMenu`, `SelectionOverlay`, `NodeCard`/`NodeField` + Node socket UI, `ThemeEditor`, `AiProvidersPanel`, `ModelsPluginsPanel`, `AddonsPanel`, `plugin_floating_panel` / `plugin_form_modal` (`PluginUiWidgetProps`, `PluginUiEvent`), `SettingsModal`/`UpdateModal`/`AssetsPanel`/`FindModal`/`NewDocumentModal`/`OpenDocumentModal`, `DuckxPromptView` + `install_dialog_prompts`) | `desktop` |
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
- Built-in themes are every `assets/themes/*.json` file (`kind: "duckx-theme"`). `ThemeCatalog` discovers that folder at runtime (beside the executable, then the working directory and its ancestors, then this crate). Adding or editing a JSON file updates the Built-in list on launch or Reload, with no Rust registration. The four stock presets are embedded and used only when that folder is missing or has no valid theme. Built-in JSON values are designer-owned and never overwritten from `Theme::duckx_light()` / `Theme::duckx_dark()` (which only act as structural fallback bases for missing keys). Built-ins stay read-only on disk; live customizations (both on built-ins and unsaved user themes) persist in `ThemeOverrides` (`theme_overrides.json` beside `config.json`) without modifying `assets/themes/*.json`, and Duplicate / Save Copy writes a user theme.
- Import `gpui_duckx::chrome_layout` for chrome constants (`CHROME_GAP`, `TITLE_BAR_ROW`, `title_bar_height()`, `tool_dock_width(...)`) to avoid colliding with `gpui_duckx::primitives::layout` (`Row`, `Column`, `Divider`).
- Call `gpui_duckx::install_dialog_prompts(cx)` once at startup (desktop feature) so `window.prompt(...)` shows the themed in-app `Dialog` on every OS instead of the native / fallback message box. Native file pickers (`prompt_for_paths`, `prompt_for_new_path`) stay native; surface their `Err` to the user (the app shows an Error snackbar).
- Call `gpui_duckx::begin_activatable_frame(window, cx)` at the start of each root view `render`. Popup outside-dismiss then delivers a left press that lands on a `Button`, dropdown, combobox, color trigger, or popover trigger, so one press closes the open popup and activates that control. A press on empty canvas is still consumed.
- `init_with` calls `sync_system_motion_preference(cx)` (reads Windows `SPI_GETCLIENTAREAANIMATION` and sets `App::set_reduce_motion`). When persisting a user override (`MotionPreference::System | Full | Reduced` in `AppConfig`), call `apply_motion_preference(cx, pref)` after `init_with`.
- **Built-in widget motion (honors `cx.reduce_motion()`):** `Switch` and `Checkbox` animate with `SpringPreset::Snappy` (remaining static under `.force_state(...)` / `.driven(true)`). `ProgressBar` springs determinate fills when given `.id(...)`, and offers `ProgressBar::indeterminate_auto(id)` for phase-locked 60 FPS sliding bars. `ModalBackdrop` fades its scrim independently from the child modal; `Modal`, `Dialog`, `Snackbar` (plus `.exiting(bool)`), `Tooltip`, `Popover` (incl. `Submenu` & `ObjectBarPopover`), `Dropdown`, `Combobox`, `ColorPicker`, and `ContextMenu` (incl. flyouts) use `with_enter_motion` / `with_presence_motion` (`use_presence` keeps `Popover`, `Dropdown`, `Combobox`, `ColorPicker`, `ProcessManager`, and the workspace file drawer mounted during their `Fast` exit without occluding input). Chrome enter motion also applies to `ObjectBar`, `AssetsPanel`, and `AssetsReopenButton`.

## 3. Non-Negotiable Design & Engineering Rules

### Frame System & Nested Curves
- Every UI surface uses one tier:
  - `Large` (radius `18`, padding `8`, gap `8`) — window-level islands, docks, large popovers, modals
  - `Medium` (radius `10`, padding `4`, gap `4`) — popovers (`Popover` and `Submenu` default; configurable `Large`/`Medium`/`Small`), `ContextMenu` (default; configurable `Large`/`Medium`/`Small`), tooltips (default), sections, cards, button/tool groups (may use `.transparent()`)
  - `Small` (radius `6`, padding `0`, gap `4` = `frame.medium.padding`) — buttons, inputs, rows, chips
  - `radius_min` (`2`) — elements smaller than `Small` (handles, progress fill, scrollbar thumb, `SocketStack`)
- **Nested Curves formula:** $R_{\text{outer}} = R_{\text{inner}} + \text{padding}_{\text{outer}}$ (`18 = 10 + 8`, `10 = 6 + 4`).
- **Global Frame System rule inputs:** Global edits customize the 4 `FrameRuleInputs` (`small.radius`, `medium.padding`, `large.padding`, `radius_min`) via `FrameTokens::from_rules` / `Theme::set_frame_rules` so `Medium`/`Large` radii auto-derive and stay shared app-wide (never per-component).
- **Gap rule:** child gap equals the containing frame's padding (inside `Small`, gap equals `frame.medium.padding`).
- **No tier skipping:** always nest `Large -> Medium -> Small`. Wrap `Small` controls inside a transparent `Frame::medium()` before placing them inside `Frame::large()`.
- **ToolDock direct-in-Large-Frame rule:** `ToolDock` places controls directly inside `Frame::dock()` (`Large`) using zero-padding `Column::gap_medium()` groups and `Button::frame_tier(FrameTier::Medium)` (plus `FrameTier::Medium` radius on the brand mark) so `18 = 10 + 8` holds with a single layer of padding (`52px` Desktop width = `2 × (8 + 1px border) + 34`).
- **ObjectBar exception:** the `ObjectBar` shell starts at `Medium` (`Frame::medium().surface(SurfaceKind::Floating).elevation(Elevation::Floating)`), so its section groups are transparent `Frame::small()` rows and its scroll strip gap is `theme.frame.gap(FrameTier::Medium)`. Never nest `Frame::medium()` groups inside it.
- **Exemptions:** fully round circles (switch knob, slider thumb, socket dot) use half-size radii. Window-edge gutter uses `chrome_layout::CHROME_GAP` (`10px`).
- **Dialogs:** never call OS message boxes directly. Use `Dialog` (app-owned state: queue, focused index, `FocusHandle`) or `window.prompt` with `install_dialog_prompts`. Every centered modal sits on `ModalBackdrop`; keyboard focus is shown with `Button::focused` / `Button::focus_ring`.
- **Zero ad-hoc literals:** read colors, radii, paddings, gaps, shadows, typography sizes, and control heights from `Theme` / `Density` tokens.

### Scrollable Containers & Edge Fade (Default Rule)
- **Every scrollable UI container MUST enable `ScrollEdgeFade` by default** on every overflowing edge (top/bottom for vertical, left/right for horizontal, all edges for dual-axis) so users can always tell at a glance that a frame, menu, toolbar strip, modal body, or panel can scroll.
- On opaque surfaces (`alpha >= 0.99`), `ScrollEdgeFade` paints the soft two-layer ease-out surface gradient fade. On translucent surfaces (`alpha < 0.99`, e.g. glass themes), it automatically switches to a subtle `1px` `theme.border` hairline plus a short inner recess shadow so it never paints an opaque tint bar over glass.
- For structured scrollable lists/grids (`Submenu`, `Dropdown`, `Combobox`, `ToolDock`, emoji/PNG/SVG grids, style preset strip), pair `ScrollEdgeFade` with `ScrollEdgeOpacity` (zero-allocation `Copy` helper, inactive on opaque surfaces) to fade only items crossing an overflowing edge via `.opacity(...)` while keeping fully-inside items at `1.0` and preserving disabled opacity (`0.42 * item_op`).
- Prefer `Frame::scroll_y(id)` / `.scroll_x(id)` / `.scroll_both(id)` (which manages a keyed `ScrollHandle`, stops scroll propagation, refreshes live on scroll, and mounts `ScrollEdgeFade` matched to the frame's `SurfaceKind` / `fill` by default via `.scroll_fade(true)`).
- When building a custom scrollable container, always pair `.track_scroll(&handle)` and `window.refresh()` inside `.on_scroll(...)` with `ScrollEdgeFade::vertical/horizontal/both(&handle)` inside a `.relative()` wrapper. Never leave a bare `.overflow_y_scroll()` / `.overflow_x_scroll()` without a scroll edge fade unless the caller explicitly opts out (`.scroll_fade(false)`).
- **Minimal menu rows:** in `Submenu` / node menus, prefer single-line `[icon] Title` rows and move descriptions into `.tooltip(...)` rather than crowding rows with inline secondary text.

### Tabler Icons & Icon-Only Buttons
- Use [Tabler Icons](https://github.com/tabler/tabler-icons) only, referenced by name via `Icon::new("name")` (default `Outline`, optional `.filled()`).
- Fetch icons locally with `powershell -ExecutionPolicy Bypass -File scripts/fetch-icons.ps1` into `assets/icons/tabler/`; never commit or vendor `.svg` icon files.
- **Button 3-tier height scale & icon-only rule:** All 5 `ButtonLayout`s (`Pill`, `IconSquare`, `Toolbar`, `ListRow`, `TabStrip`) share a unified 3-tier `ButtonSize` scale: `Small` (`22px` Desktop / `32px` Touch), `Medium` (`28px` / `38px`), and `Large` (`34px` / `44px`, default). `Button::icon_square(...)`, `Button::toolbar_icon(...)`, `Button::close()`, and any `Button` without text default their inner icon to `.fill_height()` (`IconSize::FillHeight`), sized by token padding (`control.inset_icon` / `control.inset_icon_medium` / `control.inset_icon_compact`) rather than small fixed pixel dimensions.
- **Zero-size SVG guard:** `Icon` is `flex_shrink_0`. Fill modes also keep a 1px minimum so a crushed parent cannot paint a 0×0 SVG (`gpui::elements::svg: can't render at a zero size`). A fixed size ≤ 0 skips the SVG. Icon-only buttons and number steppers do not flex-shrink below their token box. `Icon` also exposes `.transformation(gpui::Transformation)`, `.timed_transformation(gpui::TimedTransformation)`, and `.spin(bool)` / `.spin_period(Duration)` for scene-level SVG animations (keep motion within the SVG's starting bounds because GPUI clips and orders by them).

### Core-Agnostic Components
- Components implement `RenderOnce` with a fluent builder pattern and optional `.theme(theme)` / `.density(density)` overrides (falling back to global `UiTheme`).
- Components hold **zero application-core state or business logic** (`duckx-core` or downstream app domain). Parent views own state, wire callbacks (`on_click`, `on_change`, etc.), and dispatch commands.
- `CanvasWorkspace` paints a transparent title strip (`WindowTitleBar::drag_zone`) and a full-height `ToolDock::sidebar` (and forwards optional `.backdrop_split(Option<usize>)` to `CanvasStage` to dim/block background shapes during group isolation). The strip centers the document name as a non-interactive Small frame (Small-button chrome, still inside the drag region), occludes pointer hits so a node under the strip cannot take the click, and, to the right of the dock, shows Small icon buttons for new file, open, and save (filled icons) plus a control that collapses those actions (`.on_new`, `.on_open`, `.on_save`) and an optional responsive recent-files quick-open pill strip (`.recent_files(iter of RecentDocumentEntry)` / `.on_open_recent(cb)`, fitting complete pills before the centered title pill and collapsing overflow into a `+N` `Submenu` popover). A Small zoom button sits at the bottom center (`.zoom`, `.on_zoom_reset`, also Ctrl/Cmd+0), with optional `.zoom_leading(el)` and `.zoom_trailing(el)` slots flanking it. `.bottom_left` places a control on that same bottom row, inset past the tool dock (the canvas dimension field). `.assets_panel` pins the Object Info / Assets column to the right edge; `.on_open_assets` shows `AssetsReopenButton` when that column is closed. `.object_bar` centers the floating `ObjectBar` below the title strip inside a horizontal corridor that clears `ToolDock` and `AssetsPanel`. `.follow_object_bar` anchors a follow-object `ObjectBar` near the active object (`BottomLeft` default, auto-flipping to `TopLeft` on bottom overflow) and clamps both origin and max width inside `canvas_safe_insets(...)` (clearing title strip, optional docked `.object_bar`, `ToolDock`, `AssetsPanel`/`AssetsReopenButton`, and zoom control). Both slots can be used together. `.bookmarks(iter of BookmarkEntry)` and `.on_bookmark_select(cb)` wire the sidebar Bookmark jump list popup (`280×280`, `"No bookmarks"` empty state, outside-click pass-through so placing bookmarks on canvas keeps working). Undo/redo, new file (`Ctrl/Cmd+N`), and save-as stay as callbacks plus keyboard shortcuts (`.can_undo`, `.can_redo`, `.on_undo`, `.on_redo`, `.on_save_as`, optional `.focus`). With that focus handle, `V` calls `.on_tool("select")`, `R` calls `.on_tool("rect")`, `I` calls `.on_tool("image")`, `T` calls `.on_tool("text")`, `C` calls `.on_tool("code")`, `M` calls `.on_tool("markdown")`, `B` calls `.on_tool("bookmark")`, `E` calls `.on_tool("ellipse")`, `H` calls `.on_tool("polygon")`, `L` calls `.on_tool("line")`, `P` calls `.on_tool("path")`, `N` calls `.on_tool("draw")`, `O` calls `.on_tool("node")`, Tab calls `.on_toggle_edit`, Enter calls `.on_confirm`, Delete, Backspace, and `X` call `.on_delete` while the page is focused, and also when a focused child such as a Dropdown leaves the key unconsumed (focused text fields keep those keys for editing; an open overlay or dialog keeps the child-focus path from firing). A searchable Dropdown focuses its search field while the menu is open, so `X` types there; choosing an option restores trigger focus, and `X` then deletes the canvas selection, Escape calls `.on_escape`, and `Ctrl/Cmd+Alt+C` / `Ctrl/Cmd+Alt+V` call `.on_copy_style` / `.on_paste_style`, and `Ctrl/Cmd+C` / `Ctrl/Cmd+X` / `Ctrl/Cmd+V` / `Ctrl/Cmd+Shift+V` / `Ctrl/Cmd+D` call `.on_copy` / `.on_cut` / `.on_paste` / `.on_paste_in_place` / `.on_duplicate` (yielding when child inputs are focused). `Ctrl/Cmd+Shift+P` is a global chord calling `.on_prompt_palette`. `.snackbar(el)` floats a toast above the zoom control. `.dialog(el)` paints a `Dialog` above everything else, modals included. `.on_files_dropped` reports a stage-local point and the dropped paths (and `CanvasStage` paints a `.drag_over` accent border/tint highlight when attached). `CanvasShape` carries `stroke`, `stroke_width`, `stroke_dashed`, `label` (`CanvasLabel`, `CanvasTextAlign` incl. `Justify`, optional `vector_runs: Option<Vec<CanvasLabelVectorRun>>`), `outline` (`CanvasOutline` with `CanvasStrokeAlign`: `Center`/`Inner`/`Outer` and optional `stroke_geometry`), `strokes` (`Vec<CanvasStroke>` for freehand ink layers; `hit_test_shapes` hit-tests individual round-capped/dashed strokes when non-empty), `line` (`Option<CanvasLine>` for directed segments with optional start/end triangular arrowheads and segment/arrowhead hit-testing), `hit_mask` (`Option<CanvasHitMask>` compact 1-bit alpha mask built via `CanvasHitMask::from_bgra_alpha` for pre-rotated paint bounds or `CanvasHitMask::from_packed_local` for unrotated local bounds with inverse rotation and configurable `tolerance_px`, so transparent regions of SVGs, Clip Groups, and alpha-channel images click through to objects underneath), `document` (`Option<CanvasDocument>` for code/markdown cards rendered via `render_canvas_document` preserving z-order, with `CanvasDocumentKind`, `DocumentHeaderAction`, and `DocumentHeaderLayout`), `todo` (`Option<CanvasTodoList>` for interactive Todo List cards rendered via `render_canvas_todo_list` preserving z-order, with `CanvasTodoTask`, `TodoListLayout`, `TodoTaskRowLayout`, and `TodoHitZone`), `scheduled_tasks` (`Option<CanvasScheduledTasks>` for interactive Gantt timeline cards rendered via `render_canvas_scheduled_tasks` preserving z-order, with `CanvasScheduledTask`, `CanvasScheduledBar`, `ScheduledTasksLayout`, `ScheduledTaskRowLayout`, `ScheduledBarLayout`, and `ScheduledTasksHitZone`), `copy_files` (`Option<CanvasCopyFiles>` for interactive Copy Files preview cards rendered via `render_canvas_copy_files` preserving z-order, with `CanvasCopyFilesStatus`, `CanvasCopyFilesSummaryStatus`, `CanvasCopyFilesPreviewEntry`, `CopyFilesLayout`, `CopyFilesRowLayout`, and `CopyFilesHitZone`), `ascii_artboard` (`Option<CanvasAsciiArtboard>` for custom-painted monospaced Ascii Artboard cards rendered via `render_canvas_ascii_artboard` preserving z-order, with `AsciiArtboardLayout` and `AsciiHitZone`), `comic_grid` (`Option<CanvasComicGrid>` for custom-painted multi-panel Comic Grids with `CanvasComicPanel` (`broken` marks a missing or undecodable panel image) and `CanvasComicPanelImage`), `shadow: bool` (optional subtle drop shadow for axis-aligned cards such as bookmarks), and `clip_masks: Vec<CanvasOutline>` (outermost first; consecutive shapes that share the stack paint inside one GPU clip, and `hit_test_shapes` requires the point to lie in every mask fill) in addition to its fill and image. `CanvasWorkspace` also exposes `.on_key_down(|ev, window, cx| -> bool)` to intercept focused workspace keystrokes (such as Ascii Edit Mode typing/shortcuts) before default workspace shortcuts. `CanvasSelection` carries `resizable: bool`, `rotatable: bool`, `show_outline: bool`, and `line_endpoints: Option<(Point<Pixels>, Point<Pixels>)>` so straight lines/arrows render a two-endpoint selection overlay (`CanvasGesture::LineEndpoint` with `CanvasLineEndpoint::Start | End`), fixed-size or fixed-rotation objects (such as bookmarks) hide scale/rotation handles cleanly, and objects that already paint their own active/selected border (such as `NodeCard`) set `show_outline: false` so single-selection skips mounting `SelectionOverlay` when `show_outline`, `resizable`, and `rotatable` are all `false`. When `selections.len() > 1`, `CanvasWorkspace` renders a single unified oriented `SelectionOverlay::from_corners` around the combined selection (scale handles shown iff any selection has `resizable: true`, rotation handle hidden unless at least one selection has `rotatable: true`, and body clicks passing through to `CanvasStage` hit-testing) and emits `CanvasGesture::GroupScale` / `CanvasGesture::GroupRotate`. Single-selection overlays also let body clicks pass through to `CanvasStage` hit-testing (keeping scale, rotation, and line-endpoint handle captures) so empty/transparent areas of selected vector outlines (`outline`) and `hit_mask` graphics remain click-through. `CanvasShape.image` paints a GPUI texture in the shape box; a rotated shape expects that texture already baked into the box's axis-aligned bounds. `.stage_overlay` paints a stage-local element above the selection chrome. `CanvasPointer.click_count` and `CanvasGesture::Move.click_count` report multi-clicks, and `CanvasPointer.alt` / `CanvasGesture::Move.alt` report Alt. `CanvasPointer.button` is `PointerButton::Primary` or `Secondary`, and the workspace reports `Secondary` from the canvas layer so a right-click on a selection still hits. `.marquee(Some(bounds))` paints a `SelectionMarquee` in stage pixels while the select tool is active. `.on_gesture_move` and `.on_gesture_up` receive `GestureKeys` (`shift`, `control` = VK_CONTROL, `alt`) so handle and move drags can read modifier keys. Settings is the sidebar footer (`.on_settings`, `.settings_open`). The page does not store a document, history, or theme; the parent decides what the callbacks do. Active theme id is `AppConfig` (`config.json` beside the user themes folder).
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

`NodeCard` auto-fits the shared inline label column to the longest visible inline label (floor `76px`). `.label_width(Some(px))` locks that column; `.label_width(None)` lets each label size independently.
