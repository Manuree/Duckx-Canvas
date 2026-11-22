# gpui-duckx

A **Canvas & Floating Island** UI kit for [GPUI](https://www.gpui.rs/), designed around quiet floating chrome, translucent surfaces, and the mathematical **Nested Curves** Frame System (`R_outer = R_inner + padding`).

## Crate Structure

| Crate | Role |
|-------|------|
| `gpui-duckx` | Umbrella facade crate — single dependency for applications (`use gpui_duckx::prelude::*;`) |
| `gpui-duckx-theme` | Platform-agnostic design tokens, Nested Curves Frame System, `Density`, and theme JSON I/O |
| `gpui-duckx-primitives` | Core GPUI widgets (`Frame`, `Island`, `Button`, inputs, `ColorPicker`, overlays, Tabler `Icon`) |
| `gpui-duckx-desktop` | Desktop Canvas & Floating Island chrome (`WindowTitleBar`, `ToolDock`, `ObjectBar`, `ContextMenu`, selection overlays, node socket UI, modals) |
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

Initialize the global theme on app startup and build Floating Island UIs:

```rust,no_run
use gpui::{App, IntoElement};
use gpui_duckx::prelude::*;

fn startup(cx: &mut App) {
    gpui_duckx::init(cx);
}

fn toolbar_example() -> impl IntoElement {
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
