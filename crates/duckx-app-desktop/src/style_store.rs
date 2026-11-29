//! Disk persistence for user Recent Styles and Style Presets (`recent_styles.json`, `style_presets.json`).

use std::fs;
use std::path::{Path, PathBuf};

use duckx_core::{RecentStyles, StylePresets};
use gpui_duckx::AppConfig;

const RECENT_STYLES_FILE: &str = "recent_styles.json";
const STYLE_PRESETS_FILE: &str = "style_presets.json";

/// Per-user config folder shared with `AppConfig` (`%APPDATA%\DuckxCanvas` on Windows).
pub(crate) fn config_dir() -> PathBuf {
    AppConfig::default_path()
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn recent_styles_path() -> PathBuf {
    config_dir().join(RECENT_STYLES_FILE)
}

pub fn style_presets_path() -> PathBuf {
    config_dir().join(STYLE_PRESETS_FILE)
}

pub fn load_recent_styles() -> RecentStyles {
    let path = recent_styles_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return RecentStyles::default();
    };
    match RecentStyles::from_json(&raw) {
        Ok(styles) => styles,
        Err(err) => {
            log::warn!("failed to parse {}: {err:#}", path.display());
            RecentStyles::default()
        }
    }
}

pub fn save_recent_styles(styles: &RecentStyles) {
    let path = recent_styles_path();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(err) = fs::create_dir_all(parent)
    {
        log::warn!("failed to create {}: {err:#}", parent.display());
        return;
    }
    match styles.to_json_pretty() {
        Ok(json) => {
            if let Err(err) = fs::write(&path, json) {
                log::warn!("failed to write {}: {err:#}", path.display());
            }
        }
        Err(err) => log::warn!("failed to serialize recent styles: {err:#}"),
    }
}

pub fn load_style_presets() -> StylePresets {
    let path = style_presets_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return StylePresets::default();
    };
    match StylePresets::from_json(&raw) {
        Ok(presets) => presets,
        Err(err) => {
            log::warn!("failed to parse {}: {err:#}", path.display());
            StylePresets::default()
        }
    }
}

pub fn save_style_presets(presets: &StylePresets) {
    let path = style_presets_path();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(err) = fs::create_dir_all(parent)
    {
        log::warn!("failed to create {}: {err:#}", parent.display());
        return;
    }
    match presets.to_json_pretty() {
        Ok(json) => {
            if let Err(err) = fs::write(&path, json) {
                log::warn!("failed to write {}: {err:#}", path.display());
            }
        }
        Err(err) => log::warn!("failed to serialize style presets: {err:#}"),
    }
}
