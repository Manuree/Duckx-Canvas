//! Remembers the active theme across launches (ROADMAP 3.5).
//!
//! The file sits next to the user themes folder, for example
//! `%APPDATA%/Duckx/DuckxCanvas/config.json` on Windows.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::catalog::ThemeCatalog;

const FILE_NAME: &str = "config.json";
const DEFAULT_THEME: &str = "builtin:duckx-light";

fn default_true() -> bool {
    true
}

fn default_bento_gap() -> f32 {
    crate::scale::layout::CANVAS_BENTO_GAP
}

fn sanitize_bento_gap(gap: f32) -> f32 {
    if gap.is_finite() {
        gap.clamp(0.0, 512.0)
    } else {
        default_bento_gap()
    }
}

/// App-level preferences that are not part of a theme file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub active_theme_id: String,
    /// Show the quick-open recent files strip in the canvas top bar.
    #[serde(default)]
    pub topbar_recent_enabled: bool,
    #[serde(default = "default_true")]
    pub show_grid: bool,
    #[serde(default = "default_true")]
    pub snap_enabled: bool,
    #[serde(default = "default_true")]
    pub smart_guides: bool,
    #[serde(default = "default_true")]
    pub snap_to_point: bool,
    #[serde(default)]
    pub snap_to_grid: bool,
    #[serde(default = "default_bento_gap")]
    pub bento_gap: f32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_theme_id: DEFAULT_THEME.to_string(),
            topbar_recent_enabled: false,
            show_grid: true,
            snap_enabled: true,
            smart_guides: true,
            snap_to_point: true,
            snap_to_grid: false,
            bento_gap: default_bento_gap(),
        }
    }
}

impl AppConfig {
    /// `config.json` beside [`ThemeCatalog::default_user_themes_dir`].
    pub fn default_path() -> PathBuf {
        ThemeCatalog::default_user_themes_dir()
            .parent()
            .map(|dir| dir.join(FILE_NAME))
            .unwrap_or_else(|| PathBuf::from(FILE_NAME))
    }

    /// Reads `path`. A missing or unreadable file returns the default theme.
    pub fn load(path: impl AsRef<Path>) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_str(&text).unwrap_or_default();
        cfg.bento_gap = sanitize_bento_gap(cfg.bento_gap);
        cfg
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create {}", parent.display()))?;
        }
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(path, text).with_context(|| format!("write {}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_uses_the_light_preset() {
        let path = std::env::temp_dir().join(format!(
            "duckx-missing-config-{}-{}.json",
            std::process::id(),
            "absent"
        ));
        let _ = std::fs::remove_file(&path);
        let cfg = AppConfig::load(&path);
        assert_eq!(cfg.active_theme_id, "builtin:duckx-light");
        assert!(cfg.show_grid);
        assert!(cfg.snap_enabled);
        assert!(cfg.smart_guides);
        assert!(cfg.snap_to_point);
        assert!(!cfg.snap_to_grid);
        assert_eq!(cfg.bento_gap, crate::scale::layout::CANVAS_BENTO_GAP);
    }

    #[test]
    fn save_and_load_round_trip_the_active_theme() {
        let dir = std::env::temp_dir().join(format!("duckx-config-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.json");
        let config = AppConfig {
            active_theme_id: "builtin:duckx-dark".into(),
            topbar_recent_enabled: true,
            show_grid: false,
            snap_enabled: false,
            smart_guides: false,
            snap_to_point: false,
            snap_to_grid: true,
            bento_gap: 24.0,
        };
        config.save(&path).unwrap();
        let loaded = AppConfig::load(&path);
        assert_eq!(loaded, config);

        let legacy_path = dir.join("legacy-config.json");
        std::fs::write(&legacy_path, r#"{"active_theme_id":"builtin:duckx-dark"}"#).unwrap();
        let legacy_loaded = AppConfig::load(&legacy_path);
        assert_eq!(legacy_loaded.active_theme_id, "builtin:duckx-dark");
        assert!(!legacy_loaded.topbar_recent_enabled);
        assert!(legacy_loaded.show_grid);
        assert!(legacy_loaded.snap_enabled);
        assert!(legacy_loaded.smart_guides);
        assert!(legacy_loaded.snap_to_point);
        assert!(!legacy_loaded.snap_to_grid);
        assert_eq!(
            legacy_loaded.bento_gap,
            crate::scale::layout::CANVAS_BENTO_GAP
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
