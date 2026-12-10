//! User-managed custom color and gradient palette with built-in protection.
//!
//! Built-in palette colors ([`ACCENT_PALETTE`]) and built-in gradient presets
//! ([`preset_gradients`]) are immutable and never duplicated into or deleted from
//! [`UserColorPalette`].

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::catalog::ThemeCatalog;
use crate::color::Color;
use crate::gradient::{LinearGradient, preset_gradients};
use crate::presets::ACCENT_PALETTE;

const FILE_NAME: &str = "color_palette.json";

/// Compares two colors using their quantized 8-bit RGB channels (alpha ignored).
pub fn same_palette_color(a: Color, b: Color) -> bool {
    a.to_rgb8() == b.to_rgb8()
}

/// Normalizes a color to an opaque 8-bit sRGB swatch (`a = 1.0`).
pub fn normalize_palette_color(color: Color) -> Color {
    let [r, g, b] = color.to_rgb8();
    Color::rgb8(r, g, b)
}

/// Returns `true` when `color` matches any entry in the immutable 27-color [`ACCENT_PALETTE`].
pub fn is_builtin_palette_color(color: Color) -> bool {
    let rgb = color.to_rgb8();
    ACCENT_PALETTE
        .iter()
        .any(|&hex| Color::hex(hex).to_rgb8() == rgb)
}

/// Returns `true` when `gradient` matches any entry in [`preset_gradients`].
pub fn is_builtin_gradient(gradient: &LinearGradient) -> bool {
    let css = gradient.to_css();
    preset_gradients().iter().any(|g| g.to_css() == css)
}

/// Normalizes custom swatches to opaque RGB8, drops built-in colors, and deduplicates in order.
pub fn sanitize_custom_colors(colors: &[Color]) -> Vec<Color> {
    let mut out = Vec::new();
    for &c in colors {
        let norm = normalize_palette_color(c);
        if is_builtin_palette_color(norm) {
            continue;
        }
        if !out
            .iter()
            .any(|&existing| same_palette_color(existing, norm))
        {
            out.push(norm);
        }
    }
    out
}

/// Drops built-in gradient presets and deduplicates custom gradients by CSS representation.
pub fn sanitize_custom_gradients(gradients: &[LinearGradient]) -> Vec<LinearGradient> {
    let builtin_css: Vec<String> = preset_gradients()
        .iter()
        .map(LinearGradient::to_css)
        .collect();
    let mut out = Vec::new();
    let mut seen_css = Vec::new();
    for g in gradients {
        let css = g.to_css();
        if builtin_css.iter().any(|b| b == &css) || seen_css.iter().any(|s| s == &css) {
            continue;
        }
        seen_css.push(css);
        out.push(g.clone());
    }
    out
}

#[derive(Default, Serialize, Deserialize)]
struct RawUserColorPalette {
    #[serde(default)]
    colors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    gradients: Vec<LinearGradient>,
}

/// Persisted user-custom color and gradient palette (`color_palette.json`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserColorPalette {
    colors: Vec<Color>,
    gradients: Vec<LinearGradient>,
}

impl UserColorPalette {
    /// `color_palette.json` beside [`crate::AppConfig::default_path`].
    pub fn default_path() -> PathBuf {
        ThemeCatalog::default_user_themes_dir()
            .parent()
            .map(|dir| dir.join(FILE_NAME))
            .unwrap_or_else(|| PathBuf::from(FILE_NAME))
    }

    /// Reads and sanitizes `path`. Returns an empty palette if missing or unreadable.
    pub fn load(path: impl AsRef<Path>) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_json(&text)
    }

    /// Parses and sanitizes a JSON string. Invalid entries or built-ins are dropped.
    pub fn from_json(json: &str) -> Self {
        let Ok(raw) = serde_json::from_str::<RawUserColorPalette>(json) else {
            return Self::default();
        };
        let parsed_colors: Vec<Color> = raw
            .colors
            .iter()
            .filter_map(|hex| Color::from_hex(hex).ok())
            .collect();
        Self {
            colors: sanitize_custom_colors(&parsed_colors),
            gradients: sanitize_custom_gradients(&raw.gradients),
        }
    }

    /// Serializes the sanitized user custom palette to pretty JSON.
    pub fn to_json_pretty(&self) -> Result<String> {
        let raw = RawUserColorPalette {
            colors: self.colors.iter().map(|c| c.to_hex()).collect(),
            gradients: self.gradients.clone(),
        };
        serde_json::to_string_pretty(&raw).context("serialize user color palette")
    }

    /// Writes this palette to `path`, creating parent directories if needed.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create {}", parent.display()))?;
        }
        let text = self.to_json_pretty()?;
        std::fs::write(path, text).with_context(|| format!("write {}", path.display()))?;
        Ok(())
    }

    pub fn colors(&self) -> &[Color] {
        &self.colors
    }

    pub fn gradients(&self) -> &[LinearGradient] {
        &self.gradients
    }

    pub fn contains_custom_color(&self, color: Color) -> bool {
        self.colors
            .iter()
            .any(|&existing| same_palette_color(existing, color))
    }

    pub fn contains_any_color(&self, color: Color) -> bool {
        is_builtin_palette_color(color) || self.contains_custom_color(color)
    }

    /// Adds an opaque color if it is neither built-in nor already in the custom list.
    pub fn add_color(&mut self, color: Color) -> bool {
        let norm = normalize_palette_color(color);
        if self.contains_any_color(norm) {
            return false;
        }
        self.colors.push(norm);
        true
    }

    /// Removes a custom color. Built-in colors are immutable and always return `false`.
    pub fn remove_color(&mut self, color: Color) -> bool {
        if is_builtin_palette_color(color) {
            return false;
        }
        let before = self.colors.len();
        self.colors
            .retain(|&existing| !same_palette_color(existing, color));
        self.colors.len() < before
    }

    pub fn contains_custom_gradient(&self, gradient: &LinearGradient) -> bool {
        let css = gradient.to_css();
        self.gradients
            .iter()
            .any(|existing| existing.to_css() == css)
    }

    pub fn contains_any_gradient(&self, gradient: &LinearGradient) -> bool {
        is_builtin_gradient(gradient) || self.contains_custom_gradient(gradient)
    }

    /// Adds a gradient if it is neither built-in nor already in the custom list.
    pub fn add_gradient(&mut self, gradient: LinearGradient) -> bool {
        if self.contains_any_gradient(&gradient) {
            return false;
        }
        self.gradients.push(gradient);
        true
    }

    /// Removes a custom gradient. Built-in gradients are immutable and always return `false`.
    pub fn remove_gradient(&mut self, gradient: &LinearGradient) -> bool {
        if is_builtin_gradient(gradient) {
            return false;
        }
        let css = gradient.to_css();
        let before = self.gradients.len();
        self.gradients.retain(|existing| existing.to_css() != css);
        self.gradients.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_colors_cannot_be_added_or_removed() {
        let mut pal = UserColorPalette::default();
        for hex in ACCENT_PALETTE {
            let builtin = Color::hex(hex);
            assert!(is_builtin_palette_color(builtin));
            assert!(!pal.add_color(builtin));
            assert!(!pal.add_color(builtin.with_alpha(0.35)));
            assert!(!pal.remove_color(builtin));
        }
        assert!(pal.colors().is_empty());
    }

    #[test]
    fn custom_colors_normalize_dedupe_and_remove() {
        let mut pal = UserColorPalette::default();
        let custom = Color::hex(0x1e293b).with_alpha(0.4);
        assert!(pal.add_color(custom));
        assert_eq!(pal.colors(), &[Color::hex(0x1e293b)]);
        assert!(!pal.add_color(Color::hex(0x1e293b).with_alpha(0.9)));
        assert!(pal.contains_custom_color(custom));
        assert!(pal.contains_any_color(custom));

        let second = Color::hex(0xe11d48);
        assert!(pal.add_color(second));
        assert_eq!(pal.colors().len(), 2);

        assert!(pal.remove_color(Color::hex(0x1e293b).with_alpha(0.2)));
        assert_eq!(pal.colors(), &[second]);
        assert!(!pal.remove_color(Color::hex(0x1e293b)));
    }

    #[test]
    fn json_round_trip_sanitizes_builtins_duplicates_and_invalid_hexes() {
        let raw = r##"{
            "colors": ["#ffffff", "#1e293b", "#1E293B80", "not-a-color", "#e11d48", "#c77dff"]
        }"##;
        let pal = UserColorPalette::from_json(raw);
        assert_eq!(pal.colors(), &[Color::hex(0x1e293b), Color::hex(0xe11d48)]);

        let serialized = pal.to_json_pretty().unwrap();
        let reloaded = UserColorPalette::from_json(&serialized);
        assert_eq!(pal, reloaded);

        let dir = std::env::temp_dir().join(format!("duckx-palette-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("color_palette.json");
        pal.save(&path).unwrap();
        let from_disk = UserColorPalette::load(&path);
        assert_eq!(pal, from_disk);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_gradients_cannot_be_added_or_removed() {
        let mut pal = UserColorPalette::default();
        for builtin in preset_gradients() {
            assert!(is_builtin_gradient(&builtin));
            assert!(!pal.add_gradient(builtin.clone()));
            assert!(!pal.remove_gradient(&builtin));
        }
        assert!(pal.gradients().is_empty());

        let custom = LinearGradient::two_stop(25.0, Color::hex(0x1e293b), Color::hex(0xe11d48));
        assert!(!is_builtin_gradient(&custom));
        assert!(pal.add_gradient(custom.clone()));
        assert!(!pal.add_gradient(custom.clone()));
        assert_eq!(pal.gradients(), std::slice::from_ref(&custom));

        let json = pal.to_json_pretty().unwrap();
        let reloaded = UserColorPalette::from_json(&json);
        assert_eq!(reloaded.gradients(), std::slice::from_ref(&custom));

        assert!(pal.remove_gradient(&custom));
        assert!(pal.gradients().is_empty());
    }
}
