# DESIGN

> Visual & component system. Source of truth for every UI decision.
> Summarized from legacy `Duckx-GPUI` (`Design.md`, `PRODUCT.md`, `theme_params.rs`, `render/tokens.rs`,
> `assets/themes/*.json`, `components/*`) and adapted to the new crate layout in `ARCHITECTURE.md`.
> Values marked *(TBD)* are open for revision.

## 1. Design Principles

- **Canvas first, chrome second** — the user's work carries the visual weight; UI floats, recedes, and appears only when relevant.
- **Quiet by default, powerful on demand** — progressive disclosure over permanent density (e.g. hidden node sockets).
- **Tokens are the source of truth** — color, spacing, radius, elevation, and state come from `gpui-duckx-theme` (re-exported via `gpui-duckx`); no one-off values in components.
- **Mathematical balance** — one Frame System (§3): nested curves follow `R_outer = R_inner + padding`, and gap always equals the container's padding.
- **Native speed is a feature** — no decoration that costs frame time.

**Personality:** minimal, focused, quiet, precise.
**Anti-references:** toolbar-heavy legacy editors (walls of icons/panels), generic SaaS chrome, toy-like visuals, sluggish Electron feel.

## 2. Floating Island Layout

All chrome (tool dock, object bar, panels, menus, modals) floats above the canvas.

| Rule | Value | Notes |
|------|-------|-------|
| Window gutter (`chrome.gap`) | `10px` | Island distance from window edge; OS min/max/close buttons excepted |
| Title bar row | `28px` | Total title bar = `28 + 2 × chrome.gap` |
| Tool dock width | derived: `2 × (large.padding + 1px border) + button` = `52px` with `34px` buttons | Vertical Large Frame → zero-padding Medium-gap tool groups → Medium-radius buttons (`Large` button tier; matches legacy `52px`) |
| Top bar / object bar height | derived: `Medium` (`4`) floating shell → transparent `Small` groups → compact `Small` controls (height = `2 × medium.padding` + `Small` control) | Legacy single-layer bar was `36px`; Nested Curves groups + internal horizontal scroll + pinned trailing slot |
| Context menu width | `180px` | Medium Frame (§3) |
| Translucency | `panel.opacity` + `panel.blur` | Keep text contrast valid on translucent surfaces (§10) |

## 3. Frame System (Radius · Padding · Gap)

**Mandatory.** Every UI surface in the app uses exactly one of the frame tiers below. No component may define its own radius, padding, or gap — all values come from these tokens, which are user-customizable (Settings → Appearance, `gpui-duckx-theme`).

### 3.1 Frame Tiers
| Tier | Definition | Radius | Padding | Gap (between children) |
|------|------------|--------|---------|------------------------|
| **Large Frame** | Outermost frame, directly inside the window | `18` | `8` | `8` |
| **Medium Frame** | Frame nested inside a Large Frame | `10` | `4` | `4` |
| **Small Frame** | Innermost frame, always nested inside a Medium Frame | `6` | `0` | `4` (= Medium padding) |
| **Minimum radius** | Floor for anything smaller than a Small Frame | `2` | — | — |

### 3.2 Rules
1. **Nested curves:** \( R_{\text{outer}} = R_{\text{inner}} + \text{padding}_{\text{outer}} \)
   - Large `18` = Medium `10` + `8` ✓
   - Medium `10` = Small `6` + `4` ✓
2. **Gap = padding of the frame the content sits in.** Children inside a frame are spaced by that frame's padding, so the distance to the edge and the distance between items are always equal.
   *Example:* items inside a Large Frame sit `8` from the edge and `8` from each other.
   Small Frames have no padding; content inside them (icon + label) uses gap `4` (Medium padding).
3. **No tier skipping:** tiers always nest in order Large → Medium → Small. A Small Frame must be wrapped in a Medium Frame, even when the Medium has no visible background. When controls sit directly inside a `Large` Frame without an intermediate padded `Medium` wrapper (such as `ToolDock`, grouped in zero-padding columns), those controls take `Medium` radius (`10`) so `R_outer = R_inner + padding_outer` (`18 = 10 + 8`) holds without double padding.
4. **Below Small:** elements smaller than a Small Frame (transform handles, indicators, color dots, scrollbar thumbs) use `frame.radius_min` (`2`) — never less, never an ad-hoc value.
5. **Circles are shapes, not frames:** fully round elements (switch knob, slider thumb, node socket dot, avatar) are drawn as full circles (radius = half the size) and are exempt from the tiers.
6. **Window edge:** the window → Large Frame distance is `chrome.gap` (§2), not part of the frame tiers.

### 3.3 Tier Mapping
| Tier | Components |
|------|------------|
| Large | Tool dock, Popovers (Color picker, `Popover` when `.frame_tier(Large)`), Modals / Settings, Assets panel, Snackbar |
| Medium | Object bar (floating shell), `Popover` (default, or `Large`/`Small` via `.frame`/`.frame_tier`), `Submenu` (default, or `Large`/`Small` via `.frame_tier`), `ContextMenu` (default, or `Large`/`Small` via `.frame_tier`), Socket picker, Tooltips (default), `ToolDock` buttons & brand mark (`.frame_tier(Medium)` radius), sections / groups inside a modal, cards, segmented-control track, field groups, list containers, tool groups in menus (may be transparent) |
| Small | Object bar groups (transparent rows), `Popover` (optional compact), Buttons (all layouts), inputs, list rows, menu items, tabs, swatches, chips |
| Min (`2`) | Transform handles, tab indicator, scrollbar thumb, progress fill, `SocketStack` |

### 3.4 Tokens
```json
"frame": {
  "large":  { "radius": 18, "padding": 8 },
  "medium": { "radius": 10, "padding": 4 },
  "small":  { "radius": 6,  "padding": 0 },
  "radius_min": 2
}
```
- Gap is not a separate token — it is derived from the frame's `padding` (rule 2); inside a Small Frame it is `frame.medium.padding`.
- Global Frame System controls edit the 4 rule inputs (`small.radius`, `medium.padding`, `large.padding`, `radius_min`) shared app-wide (`FrameRuleInputs`), and `gpui-duckx-theme` auto-derives `medium.radius` and `large.radius` via `R_outer = R_inner + padding` while keeping `FrameTokens::validate()` / `derived_from_small()` for externally loaded JSON files.
- Components ask for a tier (`Island::large()`, `.frame(FrameTier::Medium)`), never for a number.

> Replaces the legacy radius scale (`rounded_md ≈ 6`, `rounded_xl ≈ 12`, menu padding `6`, gap `3`, etc.), which broke the nested-curve rule.

## 4. Spacing & Sizing

### 4.1 Spacing
Frame padding and gap come **only** from the Frame System (§3). The tokens below cover spacing that is not frame padding/gap:

| Token | Value | Use |
|-------|-------|-----|
| `control.inset_x` | `16px` (`18px` Touch) *(TBD)* | Horizontal text inset inside `Large` buttons (`Pill` / `TabStrip`) |
| `control.inset_x_medium` | `12px` (`15px` Touch) | Horizontal text inset inside `Medium` buttons (`Pill` / `TabStrip`) |
| `control.inset_x_compact` | `8px` (`12px` Touch) | Horizontal text inset inside `Small`/compact Small Frames (small buttons, badges, segmented items, inputs/fields, list rows, context-menu & socket-picker rows) |
| `control.inset_icon` | `8px` (`10px` Touch) | Uniform padding inside `Large` icon-only buttons (`34px` Desktop / `44px` Touch) |
| `control.inset_icon_medium` | `6px` (`8px` Touch) | Uniform padding inside `Medium` icon-only buttons (`28px` Desktop / `38px` Touch) |
| `control.inset_icon_compact` | `4px` (`6px` Touch) | Uniform padding inside `Small`/compact icon-only buttons (`22px` Desktop / `32px` Touch, or height < `button_md`) |
| `layout::DIALOG_WIDTH` | `400px` | Width of the centered message `Dialog` |
| `modal.viewport_padding` | `40px` | Minimum distance between a modal and the window edge |
| `modal.edge_grip` | `6px` (`5px` top edge) | Hit-strip thickness along modal edges for pointer resize |
| `modal.corner_grip` | `14px` (`8px` top corners) | Corner resize hit target (`8px` on top corners clears the close button) |
| `canvas.bento_gap` | `16px` | Default gap of the Bento auto-layout (document content, not UI) |

### 4.2 Control Sizes (Desktop density)
| Control | Height | Notes |
|---------|--------|-------|
| Button — `Small` (`.small()` / `.compact()`) | `22px` (`32px` Touch) | Shared across all 5 `ButtonLayout`s (`Pill`, `IconSquare`, `Toolbar`, `ListRow`, `TabStrip`); text `11px` (`Xs`), icon-only inner size `12px` (`inset_icon_compact` = `4px`) |
| Button — `Medium` (`.medium()`) | `28px` (`38px` Touch) | Shared across all 5 `ButtonLayout`s (matches `WindowTitleBar` controls & `Modal` close button on Desktop); text `12px` (`Md`), icon-only inner size `14px` (`inset_icon_medium` = `6px`) |
| Button — `Large` (`.large()`, default) | `34px` (`44px` Touch) | Default across all 5 `ButtonLayout`s (`Pill`, `IconSquare`, `Toolbar`, `ListRow`, `TabStrip`); text `14px` (`Lg`, `13px` `Base` for `ListRow`/`TabStrip`), icon-only inner size `16px` (`inset_icon` = `8px`) |
| Header / title bar of objects | `36px` | Node, Todo, Copy Files headers |
| Field row (inside objects) | `22–24px` | |
| Slider rail / thumb | `6px` / `16px` | |
| Scrollbar width | `6px` | |

### 4.3 Density Profiles (new)
| Profile | Min hit target | Use |
|---------|----------------|-----|
| `Desktop` | `22px` (`Small`) / `28px` (`Medium`) / `34px` (`Large` default) | Pointer + keyboard |
| `Touch` | `32px` (`Small`) / `38px` (`Medium`) / `44px` (`Large` default, `min_hit_target`) | Tablet / mobile (Phase 6) |

Components read sizes from the active density profile, never from literals.

## 5. Typography

| Role | Family | Size | Weight |
|------|--------|------|--------|
| UI default | `Google Sans` (`UI_FONT_FAMILY`; bundled OFL static weights in `assets/fonts/Google_Sans/`, includes Thai glyphs) | `13–14px` | Regular / Medium |
| UI small / labels | same | `11–12px` | Regular |
| Section label | same | `11px` | Medium |
| Snackbar | same | `12px` | Regular |
| Monospace (code, ASCII) | `CaskaydiaMono Nerd Font Mono` (`MONO_FONT_FAMILY`) | object-defined (ASCII default `17px`) | Regular |

Text-object font list (user content): system fonts (e.g. Arial, Courier New) plus fonts embedded in `.duckx`.

**Bundled fonts must be OFL/MIT-compatible** — bundled assets: CaskaydiaMono Nerd Font Mono (`assets/fonts/CaskaydiaMono/`) and Google Sans (`assets/fonts/Google_Sans/`, includes Thai glyphs); `Kanit` remains an optional future Thai display face. Never bundle proprietary fonts (legacy `Courier New.ttf` must not be ported). See `THIRD_PARTY_NOTICES.md`.

Type scale tokens: `text.xs 11 · text.sm 11 · text.md 12 · text.base 13 · text.lg 14 · text.xl 18`.

## 6. Color Tokens

Theme files are designer-owned JSON in `assets/themes/*.json` (`kind: "duckx-theme"`, `version: 2`), flattened to dotted paths (e.g. `button.hover_bg`). Color values are hex; opacity values are separate `*_opacity` numbers `0–1`.

**Single source of truth:** `assets/themes/*.json` holds all color, opacity, blur, and shadow values for every built-in preset. `DESIGN.md` documents only token paths/purpose and preset names — never hardcode or overwrite preset values from documentation or Rust fallback structs (`Theme::duckx_light()` / `Theme::duckx_dark()`).

### 6.1 Core
| Token | Purpose |
|-------|---------|
| `accent` | Primary brand/active highlight tint |
| `border` | Default divider and hairline border color |
| `canvas.bg` | Workspace background surface |
| `canvas.grid` | Canvas lattice grid stroke color |
| `text.primary` | Default body & heading foreground |
| `text.secondary` | Secondary labels & subtitles |
| `text.muted` | Placeholder, hint & disabled-tone foreground |
| `text.active` | Active/selected label highlight |

### 6.2 Surfaces
| Token | Purpose |
|-------|---------|
| `panel.bg` / `opacity` / `blur` | Floating island / dock background color, alpha & backdrop blur |
| `panel.border` / `border_opacity` | Panel/island border color & alpha |
| `panel_shadow_opacity` | Alpha multiplier for dock/floating/modal elevation shadows |
| `modal.bg` / `opacity` | Centered & floating modal surface color & alpha |
| `modal.border` | Modal surface border color |
| `toolbar.bg` | Toolbar background color |
| `floating.opacity` / `border` | Floating popover/menu alpha & border |
| `field.bg` / `border` / `hover_bg` | Input/well background, border & hover background |
| `snackbar.bg` | Toast notification background |
| `overlay.color` / `backdrop_opacity` | Modal scrim tint & opacity (`theme.backdrop()`) |
| `titlebar.button_hover_bg` | Window control button hover tint |

### 6.3 Controls
| Token | Purpose |
|-------|---------|
| `button.bg` / `bg_opacity` | Idle button background & alpha |
| `button.hover_bg` / `hover_bg_opacity` | Hover button background & alpha |
| `button.active_bg` / `active_bg_opacity` | Selected/active button background & alpha |
| `button.border_idle` / `border_hover` / `border_active` | Idle, hover & active button border colors |
| `button.idle_fg` / `active_fg` | Idle & active button foreground colors |
| `button.danger_fg` / `danger_border_idle` | Destructive idle text/icon & border colors |
| `button.danger_hover_bg` / `danger_border_hover` | Destructive hover background & border |
| `button.danger_active_bg` | Destructive pressed/active background |
| `button.danger_hover_fg` / `danger_active_fg` | Destructive hover & active foreground colors |
| `button.shadow_opacity` | Button drop shadow alpha (`> 0` enables shadow) |
| `slider.active_bg` / `thumb_bg` / `thumb_radius` | Slider fill, thumb fill & thumb radius |
| `switch.active_bg` | Active toggle track fill |
| `scrollbar.track` / `thumb` / `thumb_hover` | Scrollbar track, thumb & hovered thumb colors |
| `vector.x` / `y` / `z` / `w` | Vector axis indicator colors (`VectorInput`) |
| `handle.handle_color` / `handle_border` | Selection/transform handle fill & outline |
| `handle.selection_width` | Screen-space selection outline stroke width |

### 6.4 Node System
| Token | Purpose |
|-------|---------|
| `node.wire` / `node.wire_opacity` | Connection line color & alpha |
| `node.wire_preview` | Wire while dragging |
| `node.wire_width` | Default stroke width for `WirePreview` |
| `node.socket_stack.bg` / `border` / `active_border` / `width` | Bounding-box `SocketStack` container background, border, active slot outline, and outer width |
| `node.socket.<type>` | Per-`SocketType` color (Number, Text, Color, Image, Vec2, Bool, Path, Style) |
| `node.driven_fg` | Icon/label tint for a driven property |

### 6.5 Presets & Palette
- Built-in presets (`assets/themes/*.json`, auto-discovered at runtime):
  - **Duckx Light** (`duckx-light.json`)
  - **Duckx Dark** (`duckx-dark.json`)
  - **Duckx Dark Deep** (`duckx-dark-deep.json`)
  - **Catppuccin Mocha** (`catppuccin-mocha.json`)
- Dropping or editing any `*.json` file in `assets/themes/` updates the built-in catalog on launch/reload without touching Rust code.
- User color picker palette (`assets/colors/duckx-palettes.json`): 27-color swatch grid (Neutrals + Catppuccin Pastels + Vivid).

### 6.6 Token Derivation Rules
- Final surface = base color × its `*_opacity` (e.g. panel surface = `panel.bg` with alpha `panel.opacity`).
- Missing tokens fall back structurally in `gpui-duckx-theme` via `Theme::base(Appearance)` (not in components): `modal.* ← panel.*`, `floating.border ← border`, `button.border_* ← button.*_bg`, `switch.active_bg ← accent`.
- Accent drives active tints unless overridden in the theme JSON.

## 7. Elevation (Shadows)

| Tier | Token Keys | Use |
|------|------------|-----|
| `dock` | `shadow.dock_x`, `shadow.dock_y`, `shadow.dock_blur` | Tool dock, Assets panel |
| `floating` | `shadow.floating_x`, `shadow.floating_y`, `shadow.floating_blur` | Object bar, menus, popovers |
| `modal` | `shadow.modal_x`, `shadow.modal_y`, `shadow.modal_blur` | Dialogs, Settings, Modals |

Shadow alpha = `panel_shadow_opacity`. Buttons get a shadow only when `button.shadow_opacity > 0`.

## 8. Interaction States

| State | Background | Border | Foreground |
|-------|------------|--------|------------|
| Idle | `button.bg` | `border_idle` | `idle_fg` |
| Hover | `hover_bg` | `border_hover` | `text.primary` |
| Active / Selected | `active_bg` | `border_active` | `active_fg` |
| Pressed | = Active *(TBD: distinct pressed tint?)* | | |
| Disabled | Idle, reduced opacity only | | |
| Danger | `danger_*` set, same mapping | | |
| Driven (new) | Idle + `node.driven_fg` icon; value read-only | | |

Layout (pill / square / toolbar / row / tab) controls geometry only — never color.

## 9. Components

### 9.1 `gpui-duckx-primitives`
| Component | Notes |
|-----------|-------|
| `Row` / `Column` | Flex wrappers with `gap`, `align`, `justify` |
| `Frame` / `Island` | Surface for a frame tier (`Large` / `Medium` / `Small`); radius, padding, and child gap come from §3 tokens; `visible` toggle |
| `Text` | `size`, `weight`, `color` from tokens, `italic` |
| `Icon` | By name + `variant(Outline | Filled)` + `IconSize` (`.size(px)`, `.fill()`, `.fill_height()`, `.fill_width()`) — Tabler only (§9.4); never raw paths |
| `Button` | Single button type; layouts `Pill`, `IconSquare`, `Toolbar`, `ListRow`, `TabStrip`; 3-tier `ButtonSize` (`Large` default `34/44px`, `Medium` `28/38px`, `Small` `22/32px`) via `.size/.large/.medium/.small/.compact`; `.frame_tier(FrameTier)` (defaults to `Small`); `.width/.height/.fill/.padding/.icon_fill*`; icon-only buttons default inner icon to `.fill_height()`; `.focused(bool)` adds the keyboard focus ring (`Button::focus_ring`) |
| `ToggleButton` / `SegmentedControl` | Radio-group style, horizontal or vertical (`ToggleButton` supports `ButtonSize` `.size/.large/.medium/.small`) |
| `Switch` | Binary state, `switch.active_bg` |
| `Checkbox` | Binary & indeterminate (`minus` / `check`) checkbox using `Small` frame & contrast-safe icon foreground; supports `Driven` state |
| `Slider` | All numeric ranges (opacity, blur, size, radius…) |
| `NumberInput` (draggable) | Type or drag left/right to change value. Drag travel accumulates past the screen edge on Windows, with the pointer held on the field until release or focus loss. Shift scrubs at 10× and Ctrl or Cmd at 0.1×. Supports `.integer()`, `.signed(bool)`, `.scrub_speed(f32)`, and `.fill_width()` |
| `VectorInput` | Multi-axis vector input (`vec2`, `vec3`, `vec4`, `ivec2`) composing `NumberInput` axes with optional `VectorOrientation`, axis color bars (`vector.x/y/z/w` via `.show_axis_colors(bool)` or explicit `.axis_colors(Vec<Color>)`), per-axis `.axis_disabled`, and a proportional ratio lock (trailing, or between the first two axes via `.link_between(true)`) |
| `TextInput` | Field tokens |
| `Dropdown` | Field trigger + floating anchored popover (Large → Medium → Small) with optional search filter, groups/separators, icons/color dots, keyboard nav, auto-flip, compact & driven states |
| `Combobox` | Editable search field plus filtered list. Field mode anchors the list under a Small `TextInput` (`Large` floating menu). Expanded mode is one `Large` floating island: transparent `Medium` frame around the field, divider, then the list. Groups, separators, icons, descriptions, keyboard nav, empty text, compact, driven, and invalid states. Scroll-wheel and middle-click on the menu stay in the menu |
| `ColorPicker` / `SwatchGrid` / `FillPreview` | Swatch + popover / inline panel (`Solid` & multi-stop `LinearGradient` with per-stop color + opacity); presets, palette & eyedropper slot |
| `Popover` | Anchored floating popup (`Popover::new(id).trigger(el)` or `Popover::at(id, pt)`) with caller-supplied content, customizable `Frame` (`Large` / `Medium` default / `Small`), 12 placements (`TopLeft`, `TopCenter`, `BottomLeft`, `BottomCenter`, etc.), auto-flip, viewport clamp, and optional outside-click/Escape dismiss |
| `Submenu` | Anchored floating flyout submenu built on `Popover` (`Submenu::new(id, items).trigger(el)`), supporting selectable actions (`SubmenuAction` / `SubmenuItem`), nested flyout submenus (`SubmenuItem::submenu(...)`), icons, shortcuts, hover `.tooltip(...)` (preferred over inline descriptions for minimal single-line menus), optional descriptions, sections, separators, optional header/footer slots, scrollable `max_height` list with default `ScrollEdgeFade`, and empty state (`empty_text`) |
| `Divider` | Horizontal / vertical |
| `Scrollbar` | Overlay vertical, horizontal, or dual scrollbar bound to `ScrollHandle` (`ScrollbarAxis`, `ScrollbarVisibility::Auto | Always | OnHover`, `.show_track(bool)`), using `sizes.scrollbar`, `theme.scrollbar.*`, and `frame.radius_min`; supports click-to-jump and thumb drag |
| `ScrollEdgeFade` | **Default scroll affordance.** Soft two-layer ease-out gradient edge fade overlay (`ScrollEdgeFade::vertical(...)` / `::horizontal(...)` / `::both(...)`, adaptive `16–34px`) bound to a `ScrollHandle`. Must be enabled by default on every scrollable `Frame`, menu, toolbar strip, modal body, and panel (matched to its `SurfaceKind` / fill, with `window.refresh()` in `on_scroll`). Prefer `Frame::scroll_y(id)` / `.scroll_x(id)` / `.scroll_both(id)` over bare `.overflow_*_scroll()` divs |
| `Tooltip` | `title` + optional `description` (shortcut), placement `Right | Bottom`, default `Medium` Frame (`.frame_tier(FrameTier)` override) |
| `Badge` | Compact status/label pill (`Badge::new(label)`), optional icon, `.filled(bool)`, `.mono()`, `.color(...)` |
| `Snackbar` | `Success | Warning | Error | Info`, auto-dismiss duration |
| `ProgressBar` | Async jobs (crop, OCR, save) |
| `Modal` | `title`, optional `icon` / `subtitle` / `title_actions` / `tab_bar`, `content` slot (any element), `actions`; header close button matches title-bar control size (`28px` Desktop / `44px` Touch). Supports static placement and non-blocking floating mode (`ModalGeometry`): drag title bar to move, 8-way edge/corner resize with `min_size` + viewport clamping, non-blocking canvas backdrop, and shell pointer shielding |
| `Dialog` | Centered `400px` (`layout::DIALOG_WIDTH`) `Large` Modal-surface frame on `ModalBackdrop`: level icon (`info-circle` / `help-circle` / `alert-triangle` / `alert-circle`) + title + message, footer buttons by role (`Destructive` leading; `Cancel`, `Secondary`, `Primary` trailing). Replaces OS message boxes on every OS. Focus trap, Enter = default, Escape = cancel, Tab cycles. Stateless: the parent owns the queue and the focused index |
| `ModalBackdrop` | Shared full-window `theme.backdrop()` dim layer that centers its child, occludes, swallows mouse/scroll, and optionally dismisses on click. Used by `UpdateModal`, New/Open document modals, `Dialog`, and the app's file-operation overlay |

### 9.2 `gpui-duckx-desktop`
| Component | Notes |
|-----------|-------|
| `WindowTitleBar` | Custom title bar, platform window buttons. The canvas drag strip stays transparent and centers the document name as a non-interactive Small frame (same chrome as a Small button, still part of the drag region), with filled-icon Small open/save buttons beside the tool dock. `.controls_leading(el)` places one control immediately left of minimize (the app's primary Small `Update` button, shown only while a newer release is known) |
| `ToolDock` | Left vertical `Large` island (`52px` Desktop): header / scrollable tools / footer (settings) using zero-padding `Medium`-gap columns and `FrameTier::Medium`-radius buttons & brand mark; supports flyout `Submenu` items via `ToolItem::submenu(...)` (e.g. combined `Shapes` button using `circle-square` and `Line` button combining `line`/`arrow`) |
| `ObjectBar` | Context-aware toolbar on a Medium floating frame shell with transparent Small groups (`ObjectBar::new(ObjectBarProps)` preset or composable `ObjectBar::empty()` via typed `ObjectBarItem` / `ObjectBarGroup` item builders — `.section()`, `.section_with()`, `.section_group()`, `.item()`, `.trailing_item()` with auto theme/density propagation, `.visible(bool)`, `DrivenBadge`, and toolbar-aware `ObjectBarPopover` gap — plus raw `.group()`, `.group_items()`, `.child()`, `.trailing()`, `.max_width()`); supports top-docked placement and follow-object anchoring (`.follow()` / `.follow_with(ObjectBarFollow)`, default `BottomLeft` with `Bottom*` → `Top*` auto-flip and `canvas_safe_insets` clamping); internal horizontal scroll + pinned trailing slot; stops click propagation |
| `ContextMenu` | `180px` floating menu (`Medium` Frame default, `.frame_tier(FrameTier)` override) with items, flyout submenus, separators, shortcuts |
| `SelectionMarquee` | 1px border regardless of zoom; fill + border from handle tokens (supports `.origin()` / `::from_bounds()`) |
| `SelectionOverlay` | Borderless canvas `PathBuilder` outline (`handle.selection_width`) + 8 scale handles (`10px`, `frame.radius_min`), `22px` rotation handle, optional 4 corner-radius handles, oriented corners (`::from_corners`) & line mode (`::line`); `CanvasHandle` supports selected (`handle_color` fill + `1px` `handle_border`), unselected (`handle_border` fill + `1px` `handle_color`, e.g. `[]` path anchors), and active (`2px` border) states |
| `CanvasStage` | Full-size vector/image/card paint & pointer surface (`CanvasShape` + `CanvasGrid`) preserving z-order across canvas layers and interactive card overlays; supports shared vector `clip_masks` (`canvas_clip_mask`) |
| `CanvasWorkspace` | Full desktop canvas shell composing transparent title strip, `ToolDock::sidebar`, `CanvasStage`, `SelectionOverlay`, docked/follow `ObjectBar`, `AssetsPanel`, zoom reset, snackbar, and top-level `Dialog` slot; owns no document state |
| `CanvasDocument` / `CanvasTodoList` / `CanvasScheduledTasks` / `CanvasCopyFiles` / `CanvasAsciiArtboard` / `CanvasComicGrid` | Core-agnostic canvas card view models, layouts, hit-testers, and renderers mounted on `CanvasStage` (`CanvasDocument` covers Code & Markdown blocks) |
| `ThemeEditor` | Built-in vs User `ThemeCatalog` manager with swatch previews, duplicate/rename/delete/load/save, live colors/opacity/blur/shadow & Global Frame System editing |
| `AiProvidersPanel` | Settings AI Providers configuration UI (`Bionic LMStudio` default, `Ollama`, `OpenAI-compatible`, `OpenRouter`, and custom providers with endpoint, model picker, connection test, and key/header controls) |
| `SettingsModal` | Tabs + sections (`General · Appearance · AI · Add-ons · Shortcuts · About`, General first and About always last); `General` groups settings into Canvas & Grid, Workspace Chrome, and Interface & Motion cards; `Appearance` hosts `ThemeEditor` (`framed(false)`); `AI` merges `AiProvidersPanel` with `ModelsPluginsPanel` (`Providers · Models & VRAM · Tools & Presets`); `Add-ons` hosts `AddonsPanel` (`Built-in · External · Runtime`, grouped by category); `Shortcuts` renders the searchable categorized shortcut reference (`ShortcutEntry`, `default_shortcuts`); `About` shows app name/version, the update check button and status, and the repository link; supports floating move & resize via `ModalGeometry` |
| `UpdateModal` | Centered `560px` modal over the shared backdrop: installed → new version badges, release notes rendered as Markdown (same block parser as the Markdown card) in a scrollable Field frame, progress/status line, footer `Cancel` + primary `Update` (label follows `UpdateModalPhase`: Update / Downloading… / Installing… / Restart Now / Open Release Page / Retry). Cannot be dismissed while busy |
| `ProcessManager` | Bottom-right `Large` Floating Island (or collapsed `Small` status pill) monitoring background tasks (`ProcessItem`) with progress bars and cancel/dismiss callbacks |
| `NewDocumentModal` / `OpenDocumentModal` | Centered document launcher modals on `ModalBackdrop` listing recent documents (`RecentDocumentEntry`) alongside new-canvas or open-from-disk actions |
| `DuckxPromptView` / `install_dialog_prompts` | Routes GPUI `window.prompt` through `Dialog` on Windows, macOS, and Linux (`cx.set_prompt_builder`), so prompts match the theme everywhere. Native file pickers stay native |
| `AssetsPanel` | Right-edge column: Object Info card, then `Assets / SVG / PNG / Emoji`. `AssetsReopenButton` (`scan-cube`) sits on that edge when the column is closed |
| `FindModal` | `360 × 132` default; supports floating move & resize via `ModalGeometry` |
| `SocketStack` | Connected socket stack using `node.socket_stack.*` tokens (`11px` default width) and `frame.radius_min` (`2px`), growing dynamically in height by connected socket count and hidden when zero sockets are connected on a side; supports `.on_socket_click`, `.on_socket_down`, `.on_socket_up`, and `.on_socket_right_click` |
| `NodeSocketOverlay` | Bounding-box overlay placing input `SocketStack` at center-left and output `SocketStack` at center-right of any canvas object (`new(id, w, h, sockets)` / `from_bounds(id, bounds, sockets)` / `attached(id, sockets)`), with `socket_stack_bounds*` / `socket_wire_anchor*` geometry helpers and `.on_socket_down` / `.on_socket_up` / `.on_socket_right_click` |
| `SocketPicker` | `FrameTier::Medium` floating values-only popover listing sockets (`SocketPicker::new(id, sockets)`, `.width(px)`, `.height(px)`, `.highlight_compatible(bool)`, `.on_pick`, `.on_pick_down`, `.on_pick_up`); filters by compatible `SocketType` and marks connected rows |
| `WirePreview` | Cubic Bézier connection line between socket anchors or cursor (`.dashed(bool)`, `.show_endpoints(bool)` for drag preview dots), with `wire_bezier_controls` / `wire_bezier_point` / `wire_hit_test` / `wire_intersects_segment` helpers; always renders behind canvas objects/nodes (`WirePreview < per-object (Object/Node < own SocketStack) in z-order < SocketPicker`) |
| `DrivenBadge` | Marks a property fed by a connection |
| `NodeCard` | Composable Item-Builder node container (`FrameTier::Medium` shell, `FrameTier::Small` title bar, collapse/bypass states, border-centered `get_socket()` output rail, `NodeSocketOverlay::attached`, and automatic `driven` propagation) |
| `NodeField` / `NodeItem` | Item-Builder node sub-components wrapping primitives across Core Inputs (`button`, `int`, `float`, `string`, `bool`, `dropdown`, `color`, `vec2`/`vec3`/`vec4`/`ivec2`, `segmented`), Extended Inputs (`range`, `file_path`, `matrix`), Display/Feedback (`display`, `preview`, `progress`, `status`), and Layout/Escape Hatch (`section`, `row`, `divider`, `custom`) |

### 9.3 Canvas Visual Rules
- The canvas paints `canvas.bg`, then either `Lines` (a minor/major lattice from `canvas.grid`, base cell 32 world units, major every 10 minors, coarsened when zoomed out) or `Dots` (fixed-size intersection dots via a cached 2D macro-tile texture). Wheel zooms at the cursor. Middle-drag pans. A Small button at the bottom center shows the zoom percent (`zoom-reset` + label) and asks the parent to return to 100% (also Ctrl/Cmd+0).
- Shapes / paths / anything rotatable render through vector paths (Lyon), not box styling, so rotation and ellipses are exact.
- Object content and selection chrome are separate layers: content renderer never draws handles.
- Selection stroke widths are screen-space (do not scale with zoom).
- **Universal Object Creation & Resize Controls:** All box/container objects (Shapes, Text, and future blocks) use click-and-drag box-draw creation with a dashed preview (`Shift` for square, `Escape` to cancel, plain click for centered default size). Handle resizing pins the opposite edge/corner, keeps corner aspect ratio unless `Shift` is held, resizes only the outer frame by default, and proportionally scales content metrics and border/corner styles only while `Ctrl` is held.

### 9.4 Icons
- **Source:** [Tabler Icons](https://github.com/tabler/tabler-icons) **only** (MIT) — no other icon sets, no hand-drawn UI icons. Need an icon Tabler lacks → pick the closest Tabler icon or raise it as a design decision.
- **Version:** pinned in `scripts/fetch-icons.ps1` (currently `3.52.0`); upgrade deliberately and re-check used names.
- **Never committed:** icons are downloaded to `assets/icons/tabler/` (`outline/`, `filled/`, `icons.json`, `LICENSE`). The folder is git-ignored and `.githooks/pre-commit` rejects any staged `.svg` except the two Duckx logos in `assets/icons/duckx/`.
- **Setup per clone:** `git config core.hooksPath .githooks` then `powershell -ExecutionPolicy Bypass -File scripts/fetch-icons.ps1`.
- **Usage:** reference by Tabler name, e.g. `Icon::new("pointer")`, `Icon::new("star").variant(IconVariant::Filled)`. Default variant is `Outline`.
- **Fill container sizing:** `Icon` supports `IconSize` via `.size(px)` (fixed), `.fill()` (`size_full()`), `.fill_height()` (`h_full().aspect_square()`), and `.fill_width()` (`w_full().aspect_square()`), allowing containers to drive icon scale strictly through padding.
- **Icon-only button rule:** Any button without text (`IconSquare`, `Toolbar`, `Button::close()`, or a `Button` with an icon and no label/trailing text) defaults its inner icon to `.fill_height()` (`IconSize::FillHeight`) inside token-driven padding (`control.inset_icon` for `Large`, `control.inset_icon_medium` for `Medium`, `control.inset_icon_compact` for `Small`/compact or height < `button_md`, or an explicit `.padding(px)`), yielding proportional `16px` / `14px` / `12px` icons on Desktop across the 3-tier `ButtonSize` scale. Buttons that include text keep fixed density-scaled icon sizes (`icon_small` / `icon_xs`).
- **Style:** 24×24 grid, stroke `2` scaled to render size; color comes from the `currentColor` → component foreground token.
- **Distribution:** release builds may embed the icons; ship Tabler's `LICENSE` in third-party notices.
- **User content:** SVG/emoji placed on the canvas by users is document data stored inside `.duckx`, not part of this rule.

## 10. Accessibility

- **Contrast:** WCAG AA guideline — body ≥ 4.5:1, large/UI text ≥ 3:1. Check translucent islands and `text.muted` against tinted canvases when authoring themes in `assets/themes/*.json` (manual design guideline; automated tests and agents must not overwrite or reset `assets/themes/*.json` values).
- **Reduced motion:** honor OS setting; crossfade/instant alternatives.
- **Keyboard:** menus, dialogs, settings, and tool selection reachable by keyboard; tooltips show shortcuts. A `Dialog` traps focus while open: Enter / Space choose the focused (else default) button, Escape chooses cancel, Tab / Shift-Tab / arrows move focus, and the focused button shows the focus ring (`accent` at 60%, `2px` spread).

## 11. Motion

- **Duration tokens (`theme.motion` / `MotionDuration`):** `motion.fast 120ms` (hover, press, micro-interactions), `motion.base 180ms` (popover, menu, snackbar), `motion.slow 240ms` (modal, large panels). Values are sanitized to `0..=5000ms` (non-finite falls back to defaults).
- **Easing curves (`gpui-duckx-primitives::motion`):** `ease_out_cubic` for enter (`enter_animation`), `ease_in_cubic` for exit (`exit_animation`), `ease_in_out_cubic` for symmetric transitions, and `ease_out_quart` for brisk deceleration.
- **Spring presets (`SpringPreset`):** near-critically damped ($\zeta \approx 0.95\text{–}0.97$) so controls feel crisp and quiet without toy-like bounce — `Snappy` (`k=520, c=44`), `Smooth` (`k=320, c=34`), `Gentle` (`k=200, c=27`).
- **Surface enter/exit helpers (`with_enter_motion` / `with_exit_motion` / `with_presence_motion`):** fades `opacity` and shifts a subtle `6px` (`DEFAULT_SLIDE_DISTANCE_PX`) relative offset (`SlideDirection::{None, Up, Down, Left, Right}`) without disturbing sibling flex layout (GPUI `Div` has no GPU scale transform). `use_presence` keeps overlays mounted during their exit animation (default `motion.fast` `120ms` with `ease_in_cubic`) and skips exit immediately when reduced motion is active; exiting overlays stop occluding or capturing pointer input.
- **Synced ambient loops:** `synced_loop_animation(duration)` phase-locks repeating progress/spinner motion across the app with a 60 FPS cap.
- **Reduced motion (`MotionPreference`):** `System` (default; follows Windows `SPI_GETCLIENTAREAANIMATION` via `system_prefers_reduced_motion()`), `Full`, or `Reduced`, persisted in `AppConfig` and synced to GPUI's `App::set_reduce_motion(...)` via `apply_motion_preference(cx, pref)`.

## 12. Component Rules

1. Every UI unit is a reusable component (builder pattern, `RenderOnce`), exported through `gpui-duckx` and built and verified in `gpui-duckx-story` first.
2. Components take values via props/builder methods (`.appearance(tokens)`, `.density(...)`); no hard-coded colors, sizes, or icon paths.
3. Components never own app logic or `cx.listener`; the parent view wires events and dispatches `duckx-core` ops.
4. Extend an existing component before creating a new one; a genuinely new pattern must be added to this document.
5. No inline one-off UI in app entry points or top-level views.
6. Every surface declares a frame tier (§3); radius, padding, and gap are never passed as numbers.
7. Icon-only buttons (buttons without text) default their inner icon to `.fill_height()` (`IconSize::FillHeight`) inside token padding (`control.inset_icon` / `control.inset_icon_medium` / `control.inset_icon_compact`) so icons remain proportional across `Large` / `Medium` / `Small` buttons (§9.4).
8. Contextual `ObjectBar`s follow the **minimal & compact** rule: no redundant object-type pill badges, numeric controls use a leading Tabler icon + `.integer()` + `.tooltip(...)` with auto-sized 3-digit compact width (no inline `.label(...)` or manual wide `.width(...)`), and secondary style parameters (such as dash length/gap) live in `ObjectBarItem::popover_for(...)`.

## 13. Open Questions

- ~~Frame System (§3): validate vs. auto-derive Large/Medium radius when users customize tokens.~~ *(Settled in Phase 1.1: Global Frame System controls edit the 4 `FrameRuleInputs` and auto-derive `medium.radius`/`large.radius`, while `FrameTokens::validate()` catches broken externally edited JSON.)*

- Consolidate legacy token naming into a semantic layer (e.g. `surface.*`, `control.*`) or keep legacy paths for theme-file compatibility?
- ~~Ship a bundled UI font (Google Sans / Kanit) vs. system default?~~ *(Settled: bundled `Google Sans` static OFL weights as `UI_FONT_FAMILY` — includes Thai glyph coverage; `Kanit` remains optional if an alternate Thai display face is desired later.)*
- ~~Keep Impeccable Light/Dark presets?~~ *(Settled: promoted as the official Duckx Light, Duckx Dark, and Duckx Dark Deep presets.)*
- ~~Node socket/wire colors and per-type palette.~~ *(Settled in §6.4: `node.socket.<type>` and `node.wire*` tokens.)*
- ~~Motion tokens (§11).~~ *(Settled: `motion.fast 120ms`, `motion.base 180ms`, `motion.slow 240ms`, cubic easing curves, near-critically-damped `SpringPreset`s, `with_enter_motion`, and `MotionPreference` synced to OS reduced motion via `App::set_reduce_motion`.)*
