//! Duckx Canvas desktop app.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod animated_images;
mod clip_mask;
mod clipboard;
mod comic;
mod comic_bake;
mod copy_files;
mod copy_files_modal;
mod copy_files_scan;
mod custom_palette;
mod custom_png;
mod custom_svg;
mod editor;
mod emoji_library;
mod file_ops;
mod font_store;
mod gradient_path_cache;
mod images;
mod package_recovery_modal;
mod picker;
mod pip_native;
mod pip_window;
mod platform_host;
mod project;
mod recent_docs;
mod recovery;
mod style_store;
mod tasks;
mod text_edit;
mod theme_host;
mod toolbar;
mod tortoise_svn;
mod updater;

use std::path::PathBuf;

use editor::Editor;
use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_duckx::FilesystemAssets;
use gpui_platform::application;

fn startup_duckx_path() -> Option<PathBuf> {
    std::env::args_os().skip(1).map(PathBuf::from).find(|path| {
        path.is_file()
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("duckx"))
    })
}

fn main() {
    env_logger::Builder::new()
        .filter_level(log::LevelFilter::Info)
        // Temporary: suppress `ICU4X data error: No segmentation model for complex script: Thai`
        // until upstream `zed-industries/gpui` enables `icu_segmenter/auto` and `LineSegmenter::new_auto`.
        .filter_module("icu_provider", log::LevelFilter::Off)
        .parse_default_env()
        .init();

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join("assets").is_dir()
    {
        let _ = std::env::set_current_dir(dir);
    }

    let initial_path = startup_duckx_path();
    let assets = FilesystemAssets::discover();
    application().with_assets(assets).run(move |cx: &mut App| {
        text_edit::bind_text_keys(cx);
        // In-app dialogs replace OS message prompts on every platform.
        gpui_duckx::install_dialog_prompts(cx);
        if let Err(err) = gpui_duckx::load_ui_fonts(cx) {
            log::warn!("Failed to load UI fonts: {err:#}");
        }
        let bounds = Bounds::centered(None, size(px(1024.0), px(768.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Duckx Canvas".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            move |window, cx| {
                let initial = initial_path.clone();
                cx.new(|cx| Editor::new(initial, window, cx))
            },
        )
        .detach_and_log_err(cx);

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        cx.activate(true);
    });
}
