# gpui-duckx

A **Canvas & Floating Island** UI kit for [GPUI](https://www.gpui.rs/), designed around quiet floating chrome, translucent surfaces, and the mathematical **Nested Curves** Frame System (`R_outer = R_inner + padding`).

## Crate Structure

| Crate | Role |
|-------|------|
| `gpui-duckx` | Umbrella facade crate — single dependency for applications (`use gpui_duckx::prelude::*;`) |
| `gpui-duckx-theme` | Platform-agnostic design tokens, Nested Curves Frame System, `Density`, and theme JSON I/O |
| `gpui-duckx-primitives` | Core GPUI widgets (`Frame`, `Island`, `Button`, inputs, `Dropdown`, `Combobox`, `ColorPicker`, `Popover`, `Submenu`, `Dialog`, `Modal`, `ModalBackdrop`, `Scrollbar`, `ScrollEdgeFade`, `Tooltip`, Tabler `Icon`) |
| `gpui-duckx-desktop` | Desktop Canvas & Floating Island chrome (`WindowTitleBar`, `ToolDock`, `CanvasWorkspace`, `CanvasStage`, `ObjectBar`, `ContextMenu`, `SelectionOverlay`, `NodeCard`/`NodeField`, `ThemeEditor`, `AiProvidersPanel`, `UpdateModal`, `ProcessManager`, `DuckxPromptView`, modals) |
| `gpui-duckx-story` | Interactive Storybook & Theme Inspector app for previewing and stress-testing all components |

## Using in Another GPUI App

Add `gpui-duckx` as a path (or workspace) dependency:

```toml
[dependencies]
gpui-duckx = { path = "../Duckx Canvas/crates/gpui-duckx" }
```

To use only tokens and primitives without desktop-specific islands/chrome:

```toml
[dependencies]
gpui-duckx = { path = "../Duckx Canvas/crates/gpui-duckx", default-features = false }
```

Register filesystem assets (`FilesystemAssets::discover()`), initialize the global theme (`gpui_duckx::init(cx)`), and install themed in-app `window.prompt` dialogs (`gpui_duckx::install_dialog_prompts(cx)`) on startup, then call `gpui_duckx::begin_activatable_frame(window, cx)` at the top of your root view `render`:

```rust,no_run
use gpui::{App, IntoElement};
use gpui_duckx::prelude::*;

fn startup(cx: &mut App) {
    gpui_duckx::init(cx);
    gpui_duckx::install_dialog_prompts(cx);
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

## Agent Skill

A reusable Antigravity / Agent Skill for `gpui-duckx` lives at [`../../.agents/skills/gpui-duckx/SKILL.md`](../../.agents/skills/gpui-duckx/SKILL.md) (with API catalog in [`../../.agents/skills/gpui-duckx/references/components.md`](../../.agents/skills/gpui-duckx/references/components.md)). Copy or link the `gpui-duckx` skill folder into another project's `.agents/skills/` (or `~/.gemini/config/skills/` globally) to carry the UI kit rules and APIs across projects.

## Running the Storybook

From the workspace root (after running `scripts/fetch-icons.ps1` for Tabler Icons):

```powershell
cargo run -p gpui-duckx-story
```
