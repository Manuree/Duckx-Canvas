# Agent Workspace & Repository Guide

## 1. Repository Locations & Roles

Machine folders for this computer live in `PATHS.md` at the repository root. That file stays local and is not committed. Resolve every on-machine path below from the named entry there.

### Active Repository (Current Workspace)
- **Path:** `PATHS.md` → **New repository** (or the current working directory `.` when it is already that checkout)
- **Role:** **NEW REPOSITORY (Primary Target)**
- **Description:** This is the active project workspace where the new application architecture and codebase are being built from the ground up.
- **Permissions:** **READ & WRITE**. All new implementations, file creations, refactoring, and structural changes must be executed strictly within this directory.

### Legacy Repository (Reference Only)
- **Path:** `PATHS.md` → **Old repository**
- **Role:** **OLD REPOSITORY (Legacy Reference)**
- **Description:** This contains the previous version of the application. Use it strictly as a reference for existing business logic, core algorithms, shaders, or feature parity.
- **Permissions:** **READ-ONLY**. Do **NOT** modify, delete, or create any files in this directory under any circumstances.

### External GPUI Reference / Advisor (Read-Only, Non-Dependency)
- **Repository:** [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit) (formerly `gpui-component`)
- **Role:** **EXPERT / ADVISOR REFERENCE**
- **Description:** Consult as a reference when solving complex GPUI UI or engineering problems (e.g., IME/text input, focus & keybindings, popovers/`deferred`/`anchored` overlays, virtualized lists, drag gestures, custom element painting, animations, window chrome).
- **Permissions & Constraints:** **REFERENCE ONLY.** Do **NOT** add `gpui-kit` or `gpui-component` as a Cargo dependency, and do **NOT** copy-paste code directly. Study the GPUI patterns and re-implement cleanly for `gpui-duckx` following `DESIGN.md` (Canvas & Floating Island UX, Nested Curves Frame System, Tabler-only icons).

---

## 2. Operational Rules for AI Agents

1. **Strict Write Boundary:** 
   - Always verify your current working directory before creating or modifying files. 
   - Target the **New repository** path in `PATHS.md` for all code generation, configuration updates, and builds.
   - Never run destructive commands, write operations, or `git` commits inside the **Old repository** path in `PATHS.md`.

2. **Migration & Reference Strategy (Clean-Slate Approach):**
   - When asked to port a feature from the old repo, **inspect** the implementation in the **Old repository** path in `PATHS.md` first.
   - **Do not blindly copy-paste** legacy code or outdated architectural patterns. Adapt and rewrite the logic to fit the new application structure and design standards established in the **New repository** (`PATHS.md`).

3. **Icons (Tabler only, never committed):**
 - UI icons must come from [Tabler Icons](https://github.com/tabler/tabler-icons) only. Do not add other icon sets or custom icon SVGs.
 - Icons are fetched into `assets/icons/tabler/` by `scripts/fetch-icons.ps1`. Never commit, copy, or vendor icon files into the repo (including from the **Old repository icons** path in `PATHS.md`). See `DESIGN.md` §9.4.
 - **Icon-only button rule:** Any button without text (`IconSquare`, `Toolbar`, `Button::close()`, or icon-only `Button`) defaults its inner icon to `.fill_height()` (`IconSize::FillHeight`) with spacing driven by padding (`control.inset_icon` / `control.inset_icon_compact`), not small fixed pixel sizes (see `DESIGN.md` §9.4 & §12).

4. **Path Resolution & Imports:**
   - Ensure no hardcoded paths, symlinks, or relative module imports in the **New repository** point back to the **Old repository**. Both paths are in `PATHS.md`. The new repository must remain completely self-contained.
   - When a path from `PATHS.md` contains a space, wrap it in double quotes in shell and CLI commands. See the note in `PATHS.md`.

5. **Consulting `gpui-kit` / `gpui-component` (Advisor Rule):**
   - When encountering difficult GPUI framework or widget-engineering problems, consult `longbridge/gpui-kit` (formerly `gpui-component`) to see idiomatic GPUI solutions (e.g., `EntityInputHandler`, focus management, overlay positioning, scroll/virtualization, drag state).
   - Treat it strictly as an advisor/reference — never add it to `Cargo.toml` and never copy its visual design or icon sets; adapt the concepts cleanly to `gpui-duckx` and `DESIGN.md`.

6. **Keep `gpui-duckx` and its Skill in Lockstep (`.agents/skills/gpui-duckx/`):**
   - Develop and maintain `gpui-duckx` (`crates/gpui-duckx*`) and its reusable Agent Skill (`.agents/skills/gpui-duckx/SKILL.md` and `.agents/skills/gpui-duckx/references/components.md`) **together in the same change**.
   - Whenever you add, rename, or modify a crate, feature flag, design/Frame rule, component API, `prelude` export, or setup/verification step in `gpui-duckx`, update `.agents/skills/gpui-duckx/` in the same task so other projects reusing the skill never drift out of sync.

7. **Canvas Object Creation & Resize Contract (Core Rule for All Objects):**
   - **Box-Draw Creation:** Every box/rectangular canvas object (Shapes, Text, and future Code, Markdown, Frame, Todo, Table, etc.) must use the shared `BoxDraft` click-and-drag gesture (dashed preview, `Shift` square constraint, `Escape` cancel, plain-click default-size fallback, single `AddObject` undo step, return to `Select`).
     - **Exception — Flow connectors (`Payload::Flow`):** Flow is a press-drag connector, not a `BoxDraft`. It does not resize or rotate, and its curve follows its targets. Internal Flows whose attached targets all reside inside the same Container (`Payload::Frame`) may be owned by that Container (stored inside `containers/<slug>_<key>/` in `.duckx` v4); cross-boundary Flows stay at the document root and auto-detach if a target leaves the Container. `Ctrl` still scales stroke width, dash, and arrow size through `Payload::scale_parameters`.
     - **Exception — Node Objects (`Payload::Node`):** Node objects use click-to-place rather than `BoxDraft`. They resize on the frame (`supports_resize() == true`, `ResizeMode::FrameBounds`, `supports_rotation() == false`) from the Select tool and the Node tool, with no scale-handle squares. A selected node shows invisible modal-style edge grips. Most nodes resize width only (`width_locked` defaults to `true`, `height_locked` defaults to `false`); height stays content-measured. Image Output keeps both axes, and a height lock gives extra frame space to the preview. Width cannot shrink below `default_width()`. `Ctrl` scales `content_scale` through `Payload::scale_parameters`. Width, `width_locked`, height (when `height_locked`), `content_scale`, and `height_locked` persist on v2 nodes.
   - **Frame-Only Resize by Default, `Ctrl` for Proportional Scaling:** Follow the Shape object handle contract for every object kind:
     - Corner handles keep aspect ratio unless `Shift` is held; edge handles resize one axis with the opposite edge pinned.
     - Without `Ctrl`: resize **only** the outer frame/bounds; authored content metrics (`font_size`, `line_height`, `padding`, internal UI sizing) and border/corner styles (`corner_radius`, `stroke_width`, dash length/gap) stay fixed while content reflows inside the frame.
     - With `Ctrl` held: proportionally scale scalable content and style parameters from the gesture-start baseline via `Payload::scale_parameters(factor)` (reverting cleanly if `Ctrl` is released mid-drag, canceling cleanly on `Escape`, committing in one undo step on confirm).
     - Every new `Payload` variant must implement `Payload::resize_mode()` (`ResizeMode::FrameBounds` for container/content objects; `ResizeMode::TransformScale` for pure geometry/bitmap objects), `Payload::set_frame_size()`, and `Payload::scale_parameters()`.
     - Projectors/renderers must scale authored typography/UI metrics only by `viewport.zoom()`, never by `transform.scale`.

8. **Minimal & Compact `ObjectBar` Contract (Core Rule for All Objects):**
   - Never add redundant object-type pill badges (e.g., `[Text]`, `[Shape]`) to contextual `ObjectBar`s when the controls already identify the object.
   - Every numeric control in an `ObjectBar` must use a leading Tabler icon (`.icon(...)`, e.g., `text-size`, `box-padding`, `square-dashed`, `border-radius`), `.integer()` where whole-unit values suffice, a `.tooltip(...)`, and NO inline `.label(...)` or wide manual `.width(...)` — let `ObjectBarNumber` auto-size to `compact_digits_width(3)` (`44px` Desktop / `52px` Touch).
   - Tuck secondary parameters (such as Dashline toggle, Dash length, Dash gap) into an `ObjectBarItem::popover_for(...)` rather than permanently expanding the bar.
   - Color controls use swatch-only / outline-swatch triggers with tooltips; picking a visible stroke color with `0` width auto-reveals a default stroke (`2.0`).

9. **Core API & Desktop Shell Boundary (Non-Negotiable):**
   - **Never mutate `Document` directly from UI:** Keep `Session::document_mut()` (`#[cfg(test)] pub(crate)`) and `Session::remove_object()` (`pub(crate)`) sealed inside `duckx-core`. All undoable edits must go through `Session::exec(...)` (one-shot operators) or `invoke_payload_edit` / `modal_update_payload` / `modal_confirm` / `modal_cancel` (live interactive payload drags).
   - **Non-history view/runtime state:** Transient UI-driven fields stored on payloads (scroll offsets, timeline zoom, measured font metrics, scan summaries) must never bypass `Session` with `document_mut()`; add narrow typed setters in `duckx-core/src/ops/view_state.rs` instead.
   - **No duplicated context state:** Do not mirror `Session::context()` state on `Editor` (e.g., no `Editor::tool: String`); use `session.context().tool()` (`ToolKind::as_id()` / `ToolKind::from_id()`) and `session.context().mode()` as the single source of truth.
   - **No `Editor` flag soup or god-files:** Group UI state for new features/modes into domain sub-structs (each owning `.reset()` / `.close_popovers()` wired into `close_transient_popovers()` and `clear_document_transient_state()`), and place handlers in focused submodules under `crates/duckx-app-desktop/src/editor/` (keep individual files well under ~1,500–2,000 lines).
   - **OS services & generation-tracked caches:** Route Core-required OS services through `duckx_core::host` (`TextMeasurer`, `ClipboardEffects`, `PlatformHost`, implemented in `crates/duckx-app-desktop/src/platform_host.rs`), and place `object.generation()`-keyed render caches in `duckx-render` (`PathGeometryCache` for GPUI vector paths; `TessellationCache` for raw-mesh backends).

10. **Built-in Themes Are Designer-Owned JSON (`assets/themes/*.json`):**
   - `assets/themes/*.json` is the sole designer-owned source of truth for built-in theme color, opacity, blur, and shadow values.
   - Never reset, overwrite, or auto-tune values in `assets/themes/*.json` (for WCAG adjustments, doc sync, or Rust fallback parity) unless the user explicitly instructs you to edit a specific theme file.
   - `DESIGN.md` (§6–§7) documents only token paths, purpose, and built-in preset names — never hardcode per-theme color/shadow values in docs or contrast-enforcing tests over `assets/themes/*.json`.
   - `Theme::duckx_light()` / `Theme::duckx_dark()` in `crates/gpui-duckx-theme/src/tokens.rs` exist strictly as structural fallback bases (`Theme::base(Appearance)`) when user JSON omits optional keys, not to override `assets/themes/*.json`.

11. **Headless & CLI Feature Parity Lockstep (`duckx-core` + `duckx-cli` + `.agents/skills/duckx-headless/`):**
   - Whenever you add or modify any feature that does not strictly require interactive GUI or OS windowing (e.g. a new `Payload` variant, `NodeKind`, socket, operator in `duckx_core::ops`, layout/geometry/image operation, export format, or lint rule), **expose it in `duckx-core`'s headless Command API and `duckx-cli` (CLI + MCP) in the same change**.
   - Keep these surfaces in lockstep in the same task:
     - `crates/duckx-core/src/{schema.rs,command.rs,lint.rs}`: JSON payload codec/defaults, serializable `Command` variant(s) (supporting `"as"`/`"$alias"` bindings and `FsPolicy`), and deterministic lint rules where applicable.
     - `crates/duckx-cli/src/{lib.rs,schema_cmd.rs,mcp.rs}`: CLI subcommand/flags, `command_catalog()` entry, MCP tool support (`exec`/`inspect`/`export`/`render_node`), and `#[cfg(feature = "render")]` / `#[cfg(feature = "ocr")]` feature-gating so `--no-default-features` continues to compile cleanly.
     - `.agents/skills/duckx-headless/SKILL.md`: update when adding/changing CLI subcommands, exit codes, MCP tools, or key batch commands so headless agent docs stay in sync.
   - Verify parity with `cargo test -p duckx-cli`, `cargo test -p duckx-cli --no-default-features`, and `cargo clippy -p duckx-cli --no-deps --all-targets -- -D warnings` (both default and `--no-default-features`).

12. **Safe `duckx-cli` Execution & Live Bridge Preference:**
   - When inspecting or editing `.duckx` files, prefer `duckx-cli` from `PATH` (or the Live Bridge: `duckx-cli mcp --attach` / `--live` when the desktop app is running).
   - Never run `target\debug\duckx-cli.exe` directly without running `cargo build -p duckx-cli` first — it can be a stale binary from an older commit.
   - If any `duckx-cli` command exits with code `5` (recovery or newer `app_version` safety guard), **never** pass `--allow-recovery` or `allow_recovery: true` automatically. Stop, check `duckx-cli --version`, inspect the file with `duckx-cli inspect <file> --json`, and report to the user.
