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

/// Default camera glide smoothness (`0.0` = instant, `1.0` = cinematic).
pub const DEFAULT_CAMERA_SMOOTHNESS: f32 = 0.5;

fn default_camera_smoothness() -> f32 {
    DEFAULT_CAMERA_SMOOTHNESS
}

/// Clamps persisted/input camera smoothness to `0.0..=1.0`, falling back to default on non-finite values.
pub fn sanitize_camera_smoothness(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        DEFAULT_CAMERA_SMOOTHNESS
    }
}

/// User preference for UI animations (DESIGN.md §10, §11).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionPreference {
    /// Follow the operating system's reduced-motion setting.
    #[default]
    System,
    /// Always play UI animations regardless of OS setting.
    Full,
    /// Always reduce motion (instant / crossfade alternatives).
    Reduced,
}

impl MotionPreference {
    pub const ALL: [MotionPreference; 3] = [
        MotionPreference::System,
        MotionPreference::Full,
        MotionPreference::Reduced,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MotionPreference::System => "System",
            MotionPreference::Full => "Full",
            MotionPreference::Reduced => "Reduced",
        }
    }

    pub fn index(self) -> usize {
        match self {
            MotionPreference::System => 0,
            MotionPreference::Full => 1,
            MotionPreference::Reduced => 2,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// Returns `true` when reduced motion should be active.
    pub fn resolve(self, os_prefers_reduced: bool) -> bool {
        match self {
            MotionPreference::System => os_prefers_reduced,
            MotionPreference::Full => false,
            MotionPreference::Reduced => true,
        }
    }
}

/// Visual rendering style for the canvas background grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridStyle {
    /// Minor/major hairline lattice.
    #[default]
    Lines,
    /// Fixed-size dots painted at grid intersections.
    Dots,
}

impl GridStyle {
    pub const ALL: [GridStyle; 2] = [GridStyle::Lines, GridStyle::Dots];

    pub fn label(self) -> &'static str {
        match self {
            GridStyle::Lines => "Lines",
            GridStyle::Dots => "Dots",
        }
    }

    pub fn index(self) -> usize {
        match self {
            GridStyle::Lines => 0,
            GridStyle::Dots => 1,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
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
    #[serde(default)]
    pub grid_style: GridStyle,
    #[serde(default = "default_true")]
    pub snap_enabled: bool,
    #[serde(default = "default_true")]
    pub smart_guides: bool,
    #[serde(default = "default_true")]
    pub snap_to_point: bool,
    #[serde(default)]
    pub snap_to_grid: bool,
    #[serde(default = "default_true")]
    pub show_node_wires: bool,
    #[serde(default = "default_bento_gap")]
    pub bento_gap: f32,
    #[serde(default)]
    pub motion_preference: MotionPreference,
    #[serde(default = "default_camera_smoothness")]
    pub camera_smoothness: f32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_theme_id: DEFAULT_THEME.to_string(),
            topbar_recent_enabled: false,
            show_grid: true,
            grid_style: GridStyle::Lines,
            snap_enabled: true,
            smart_guides: true,
            snap_to_point: true,
            snap_to_grid: false,
            show_node_wires: true,
            bento_gap: default_bento_gap(),
            motion_preference: MotionPreference::System,
            camera_smoothness: DEFAULT_CAMERA_SMOOTHNESS,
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
        cfg.camera_smoothness = sanitize_camera_smoothness(cfg.camera_smoothness);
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
        assert_eq!(cfg.grid_style, GridStyle::Lines);
        assert!(cfg.snap_enabled);
        assert!(cfg.smart_guides);
        assert!(cfg.snap_to_point);
        assert!(!cfg.snap_to_grid);
        assert!(cfg.show_node_wires);
        assert_eq!(cfg.bento_gap, crate::scale::layout::CANVAS_BENTO_GAP);
        assert_eq!(cfg.motion_preference, MotionPreference::System);
        assert_eq!(cfg.camera_smoothness, DEFAULT_CAMERA_SMOOTHNESS);
    }

    #[test]
    fn motion_preference_resolve_and_index() {
        assert!(!MotionPreference::System.resolve(false));
        assert!(MotionPreference::System.resolve(true));
        assert!(!MotionPreference::Full.resolve(true));
        assert!(MotionPreference::Reduced.resolve(false));

        for (i, pref) in MotionPreference::ALL.iter().copied().enumerate() {
            assert_eq!(pref.index(), i);
            assert_eq!(MotionPreference::from_index(i), Some(pref));
        }
        assert_eq!(MotionPreference::from_index(99), None);
    }

    #[test]
    fn grid_style_index_and_labels() {
        for (i, style) in GridStyle::ALL.iter().copied().enumerate() {
            assert_eq!(style.index(), i);
            assert_eq!(GridStyle::from_index(i), Some(style));
        }
        assert_eq!(GridStyle::Lines.label(), "Lines");
        assert_eq!(GridStyle::Dots.label(), "Dots");
        assert_eq!(GridStyle::from_index(99), None);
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
            grid_style: GridStyle::Dots,
            snap_enabled: false,
            smart_guides: false,
            snap_to_point: false,
            snap_to_grid: true,
            show_node_wires: false,
            bento_gap: 24.0,
            motion_preference: MotionPreference::Reduced,
            camera_smoothness: 0.75,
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
        assert_eq!(legacy_loaded.grid_style, GridStyle::Lines);
        assert!(legacy_loaded.snap_enabled);
        assert!(legacy_loaded.smart_guides);
        assert!(legacy_loaded.snap_to_point);
        assert!(!legacy_loaded.snap_to_grid);
        assert!(legacy_loaded.show_node_wires);
        assert_eq!(
            legacy_loaded.bento_gap,
            crate::scale::layout::CANVAS_BENTO_GAP
        );
        assert_eq!(legacy_loaded.motion_preference, MotionPreference::System);
        assert_eq!(legacy_loaded.camera_smoothness, DEFAULT_CAMERA_SMOOTHNESS);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_camera_smoothness_clamps_and_handles_non_finite() {
        assert_eq!(sanitize_camera_smoothness(-0.5), 0.0);
        assert_eq!(sanitize_camera_smoothness(1.8), 1.0);
        assert_eq!(sanitize_camera_smoothness(0.35), 0.35);
        assert_eq!(
            sanitize_camera_smoothness(f32::NAN),
            DEFAULT_CAMERA_SMOOTHNESS
        );
        assert_eq!(
            sanitize_camera_smoothness(f32::INFINITY),
            DEFAULT_CAMERA_SMOOTHNESS
        );
        assert_eq!(
            sanitize_camera_smoothness(f32::NEG_INFINITY),
            DEFAULT_CAMERA_SMOOTHNESS
        );
    }
}
