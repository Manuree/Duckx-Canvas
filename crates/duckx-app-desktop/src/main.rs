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

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use editor::Editor;
use gpui::{App, Bounds, Pixels, TitlebarOptions, WindowBounds, WindowOptions, point, prelude::*, px, size};
use gpui_duckx::FilesystemAssets;
use gpui_platform::application;

const DEFAULT_WINDOW_WIDTH: f32 = 1024.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 768.0;
const WINDOW_CASCADE_STEP: f32 = 28.0;
const WINDOW_WRAP_MARGIN: f32 = 32.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LaunchOptions {
    pub(crate) initial_path: Option<PathBuf>,
    pub(crate) new_window: bool,
    pub(crate) window_origin: Option<(f32, f32)>,
    pub(crate) recover_slot: Option<PathBuf>,
}

fn parse_window_origin(raw: &str) -> Option<(f32, f32)> {
    let (xs, ys) = raw.split_once(',')?;
    let x = xs.trim().parse::<f32>().ok()?;
    let y = ys.trim().parse::<f32>().ok()?;
    if x.is_finite() && y.is_finite() {
        Some((x, y))
    } else {
        None
    }
}

fn is_startup_duckx_candidate(path: &Path) -> bool {
    path.is_file()
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("duckx"))
}

pub(crate) fn parse_launch_options(args: impl IntoIterator<Item = OsString>) -> LaunchOptions {
    let mut opts = LaunchOptions::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if let Some(s) = arg.to_str() {
            if s == "--new-window" {
                opts.new_window = true;
                continue;
            }
            if s == "--window-origin" {
                if let Some(val) = iter.next()
                    && let Some(val_str) = val.to_str()
                {
                    opts.window_origin = parse_window_origin(val_str);
                }
                continue;
            }
            if let Some(rest) = s.strip_prefix("--window-origin=") {
                opts.window_origin = parse_window_origin(rest);
                continue;
            }
            if s == "--recover" {
                if let Some(val) = iter.next() {
                    opts.recover_slot = Some(PathBuf::from(val));
                }
                continue;
            }
            if let Some(rest) = s.strip_prefix("--recover=") {
                if !rest.is_empty() {
                    opts.recover_slot = Some(PathBuf::from(rest));
                }
                continue;
            }
            if s.starts_with("--") {
                continue;
            }
        }
        if opts.initial_path.is_none() {
            let path = PathBuf::from(arg);
            if is_startup_duckx_candidate(&path) {
                opts.initial_path = Some(path);
            }
        }
    }
    opts
}

pub(crate) fn spawn_new_window(
    path: Option<&Path>,
    cascade_from: Option<Bounds<Pixels>>,
) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Failed to locate executable: {e}"))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--new-window");
    if let Some(bounds) = cascade_from {
        let next_x = bounds.origin.x.as_f32() + WINDOW_CASCADE_STEP;
        let next_y = bounds.origin.y.as_f32() + WINDOW_CASCADE_STEP;
        cmd.arg("--window-origin")
            .arg(format!("{next_x:.0},{next_y:.0}"));
    }
    if let Some(path) = path {
        cmd.arg(path);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open new window: {e}"))
}

pub(crate) fn spawn_recovery_window(
    slot_dir: &Path,
    cascade_from: Option<Bounds<Pixels>>,
) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Failed to locate executable: {e}"))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--new-window");
    if let Some(bounds) = cascade_from {
        let next_x = bounds.origin.x.as_f32() + WINDOW_CASCADE_STEP;
        let next_y = bounds.origin.y.as_f32() + WINDOW_CASCADE_STEP;
        cmd.arg("--window-origin")
            .arg(format!("{next_x:.0},{next_y:.0}"));
    }
    cmd.arg("--recover").arg(slot_dir);
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open recovery window: {e}"))
}

fn resolve_initial_window_placement(
    window_origin: Option<(f32, f32)>,
    cx: &App,
) -> (Bounds<Pixels>, Option<gpui::DisplayId>) {
    let win_size = size(px(DEFAULT_WINDOW_WIDTH), px(DEFAULT_WINDOW_HEIGHT));
    let Some((raw_x, raw_y)) = window_origin else {
        return (Bounds::centered(None, win_size, cx), None);
    };
    let raw_pt = point(px(raw_x), px(raw_y));
    let displays = cx.displays();
    let display = displays
        .iter()
        .find(|d| d.bounds().contains(&raw_pt))
        .or_else(|| displays.first());
    let Some(display) = display else {
        return (Bounds::new(raw_pt, win_size), None);
    };
    let db = display.bounds();
    let max_x = (db.origin.x + db.size.width - win_size.width).max(db.origin.x);
    let max_y = (db.origin.y + db.size.height - win_size.height).max(db.origin.y);
    let mut x = px(raw_x);
    let mut y = px(raw_y);
    if x + win_size.width > db.origin.x + db.size.width {
        x = db.origin.x + px(WINDOW_WRAP_MARGIN);
    }
    if y + win_size.height > db.origin.y + db.size.height {
        y = db.origin.y + px(WINDOW_WRAP_MARGIN);
    }
    let clamped = point(x.clamp(db.origin.x, max_x), y.clamp(db.origin.y, max_y));
    (Bounds::new(clamped, win_size), Some(display.id()))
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

    let launch = parse_launch_options(std::env::args_os().skip(1));
    let assets = FilesystemAssets::discover();
    application().with_assets(assets).run(move |cx: &mut App| {
        text_edit::bind_text_keys(cx);
        // In-app dialogs replace OS message prompts on every platform.
        gpui_duckx::install_dialog_prompts(cx);
        if let Err(err) = gpui_duckx::load_ui_fonts(cx) {
            log::warn!("Failed to load UI fonts: {err:#}");
        }
        let (bounds, display_id) = resolve_initial_window_placement(launch.window_origin, cx);
        let initial_path = launch.initial_path.clone();
        let is_new_window = launch.new_window;
        let recover_slot = launch.recover_slot.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id,
                titlebar: Some(TitlebarOptions {
                    title: Some("Duckx Canvas".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            move |window, cx| {
                let initial = initial_path.clone();
                let recover = recover_slot.clone();
                cx.new(|cx| Editor::new(initial, is_new_window, recover, window, cx))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn os_args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parse_launch_options_handles_duckx_path() {
        let opts = parse_launch_options(os_args(&["board.duckx"]));
        assert_eq!(opts.initial_path, Some(PathBuf::from("board.duckx")));
        assert!(!opts.new_window);
        assert_eq!(opts.window_origin, None);
    }

    #[test]
    fn parse_launch_options_handles_new_window_and_origin_variants() {
        let opts = parse_launch_options(os_args(&["--new-window", "--window-origin", "120,84"]));
        assert_eq!(opts.initial_path, None);
        assert!(opts.new_window);
        assert_eq!(opts.window_origin, Some((120.0, 84.0)));

        let opts_eq = parse_launch_options(os_args(&["--window-origin=120,84", "demo.DUCKX"]));
        assert_eq!(opts_eq.initial_path, Some(PathBuf::from("demo.DUCKX")));
        assert!(!opts_eq.new_window);
        assert_eq!(opts_eq.window_origin, Some((120.0, 84.0)));
    }

    #[test]
    fn parse_launch_options_handles_combined_args_and_ignores_unknown_flags() {
        let opts = parse_launch_options(os_args(&[
            "--unknown-flag",
            "--new-window",
            "--window-origin",
            "40, 60",
            "workspace.duckx",
            "second.duckx",
        ]));
        assert_eq!(opts.initial_path, Some(PathBuf::from("workspace.duckx")));
        assert!(opts.new_window);
        assert_eq!(opts.window_origin, Some((40.0, 60.0)));
        assert_eq!(opts.recover_slot, None);
    }

    #[test]
    fn parse_launch_options_handles_recover_flag_variants() {
        let opts = parse_launch_options(os_args(&[
            "--new-window",
            "--recover",
            "C:/tmp/recovery/claiming-12-1",
        ]));
        assert!(opts.new_window);
        assert_eq!(
            opts.recover_slot,
            Some(PathBuf::from("C:/tmp/recovery/claiming-12-1"))
        );

        let opts_eq = parse_launch_options(os_args(&[
            "--recover=C:/tmp/recovery/claiming-12-2",
        ]));
        assert_eq!(
            opts_eq.recover_slot,
            Some(PathBuf::from("C:/tmp/recovery/claiming-12-2"))
        );
    }
}
