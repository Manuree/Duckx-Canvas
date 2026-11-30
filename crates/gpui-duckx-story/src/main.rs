//! Standalone entry point for `gpui-duckx-story` (Phase 1 Storybook).
//!
//! Run with: `cargo run -p gpui-duckx-story` (or `cargo run`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod device_frame;
mod state;
mod stories;
mod story_shell;
mod theme_inspector;

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_duckx::FilesystemAssets;
use gpui_platform::application;
use story_shell::StoryApp;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // Ensure `assets/` is reachable when launched directly from `target/...`.
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join("assets").is_dir()
    {
        let _ = std::env::set_current_dir(dir);
    }

    let assets = FilesystemAssets::discover();
    application().with_assets(assets).run(|cx: &mut App| {
        gpui_duckx::install_dialog_prompts(cx);
        if let Err(err) = gpui_duckx::load_ui_fonts(cx) {
            log::warn!("Failed to load UI fonts: {err:#}");
        }
        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("gpui-duckx — Storybook".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            |_window, cx| cx.new(StoryApp::new),
        )
        .expect("failed to open gpui-duckx Storybook window");

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        cx.activate(true);
    });
}
