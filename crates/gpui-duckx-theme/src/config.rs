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

/// App-level preferences that are not part of a theme file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub active_theme_id: String,
    /// Show the quick-open recent files strip in the canvas top bar.
    #[serde(default)]
    pub topbar_recent_enabled: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_theme_id: DEFAULT_THEME.to_string(),
            topbar_recent_enabled: false,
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
        serde_json::from_str(&text).unwrap_or_default()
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
        assert_eq!(
            AppConfig::load(&path).active_theme_id,
            "builtin:duckx-light"
        );
    }

    #[test]
    fn save_and_load_round_trip_the_active_theme() {
        let dir = std::env::temp_dir().join(format!("duckx-config-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.json");
        let config = AppConfig {
            active_theme_id: "builtin:duckx-dark".into(),
            topbar_recent_enabled: true,
        };
        config.save(&path).unwrap();
        let loaded = AppConfig::load(&path);
        assert_eq!(loaded.active_theme_id, "builtin:duckx-dark");
        assert!(loaded.topbar_recent_enabled);

        let legacy_path = dir.join("legacy-config.json");
        std::fs::write(&legacy_path, r#"{"active_theme_id":"builtin:duckx-dark"}"#).unwrap();
        let legacy_loaded = AppConfig::load(&legacy_path);
        assert_eq!(legacy_loaded.active_theme_id, "builtin:duckx-dark");
        assert!(!legacy_loaded.topbar_recent_enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
