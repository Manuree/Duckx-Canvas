//! Disk persistence for user Recent Styles and Style Presets (`recent_styles.json`, `style_presets.json`).

use std::fs;
use std::path::PathBuf;

use duckx_core::{AppPaths, RecentStyles, StylePresets};

/// Per-user config folder shared across desktop, CLI, and services.
pub(crate) fn config_dir() -> PathBuf {
    AppPaths::resolve().config_dir().to_path_buf()
}

pub fn recent_styles_path() -> PathBuf {
    AppPaths::resolve().recent_styles_path()
}

pub fn style_presets_path() -> PathBuf {
    AppPaths::resolve().style_presets_path()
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
