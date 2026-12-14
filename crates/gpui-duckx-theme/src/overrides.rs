//! Per-theme diff/override cache (`theme_overrides.json`).
//!
//! Stores only the appearance and token paths that differ from each theme's
//! base definition (built-in preset or saved user JSON), keeping `assets/themes/*.json`
//! untouched while persisting live customizations across app launches.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use serde_json::{Map, Value};

use crate::catalog::ThemeCatalog;
use crate::color::Color;
use crate::tokens::{Appearance, TOKENS, Theme, TokenKind, TokenValue, token_info};

const FILE_NAME: &str = "theme_overrides.json";
const OVERRIDES_VERSION: u64 = 1;
const NUMBER_EPSILON: f32 = 1e-4;

/// Sparse per-theme override relative to a base [`Theme`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeOverride {
    pub appearance: Option<Appearance>,
    pub tokens: BTreeMap<String, TokenValue>,
}

impl ThemeOverride {
    /// Returns `true` when no appearance or token overrides are present.
    pub fn is_empty(&self) -> bool {
        self.appearance.is_none() && self.tokens.is_empty()
    }

    /// Computes the sparse diff from `base` to `current`.
    pub fn diff(base: &Theme, current: &Theme) -> Self {
        let appearance = (current.appearance != base.appearance).then_some(current.appearance);
        let mut tokens = BTreeMap::new();
        for info in TOKENS {
            let (Some(base_val), Some(cur_val)) = (base.get(info.path), current.get(info.path))
            else {
                continue;
            };
            let differs = match (base_val, cur_val) {
                (TokenValue::Color(a), TokenValue::Color(b)) => a.to_hex() != b.to_hex(),
                (TokenValue::Number(a), TokenValue::Number(b)) => (a - b).abs() > NUMBER_EPSILON,
                _ => true,
            };
            if differs {
                tokens.insert(info.path.to_string(), cur_val);
            }
        }
        Self { appearance, tokens }
    }

    /// Applies these overrides onto `theme` in place.
    pub fn apply(&self, theme: &mut Theme) {
        if let Some(appearance) = self.appearance {
            theme.appearance = appearance;
        }
        for (path, value) in &self.tokens {
            theme.set(path, *value);
        }
    }

    /// Returns a clone of `base` with these overrides applied.
    pub fn applied(&self, base: &Theme) -> Theme {
        let mut out = base.clone();
        self.apply(&mut out);
        out
    }
}

/// Persistent collection of per-theme overrides (`theme_overrides.json`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeOverrides {
    themes: BTreeMap<String, ThemeOverride>,
}

fn number_value(n: f32) -> Value {
    let rounded = (n as f64 * 10_000.0).round() / 10_000.0;
    serde_json::Number::from_f64(rounded)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn parse_token_value(kind: TokenKind, v: &Value) -> Option<TokenValue> {
    match kind {
        TokenKind::Color => v
            .as_str()
            .and_then(|s| Color::from_hex(s).ok())
            .map(TokenValue::Color),
        TokenKind::Number => v
            .as_f64()
            .filter(|n| n.is_finite())
            .map(|n| TokenValue::Number(n as f32)),
    }
}

impl ThemeOverrides {
    /// `theme_overrides.json` beside [`AppConfig::default_path`](crate::config::AppConfig::default_path).
    pub fn default_path() -> PathBuf {
        ThemeCatalog::default_user_themes_dir()
            .parent()
            .map(|dir| dir.join(FILE_NAME))
            .unwrap_or_else(|| PathBuf::from(FILE_NAME))
    }

    /// Reads `path`. A missing, unreadable, or invalid file returns an empty cache.
    pub fn load(path: impl AsRef<Path>) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_json(&text).unwrap_or_default()
    }

    /// Writes the override cache to `path`, creating parent directories as needed.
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

    /// Parses overrides from JSON, ignoring unknown token paths and invalid values.
    pub fn from_json(json: &str) -> Result<Self> {
        let root: Value = serde_json::from_str(json).context("theme overrides must be JSON")?;
        let obj = root
            .as_object()
            .context("theme overrides root must be a JSON object")?;
        let version = obj.get("version").and_then(Value::as_u64).unwrap_or(1);
        if version > OVERRIDES_VERSION {
            bail!(
                "theme overrides version {version} is newer than supported ({OVERRIDES_VERSION})"
            );
        }

        let mut themes = BTreeMap::new();
        if let Some(themes_obj) = obj.get("themes").and_then(Value::as_object) {
            for (theme_id, raw_entry) in themes_obj {
                let Some(entry_obj) = raw_entry.as_object() else {
                    continue;
                };
                let appearance = entry_obj
                    .get("appearance")
                    .and_then(Value::as_str)
                    .and_then(|s| {
                        if s.eq_ignore_ascii_case("dark") {
                            Some(Appearance::Dark)
                        } else if s.eq_ignore_ascii_case("light") {
                            Some(Appearance::Light)
                        } else {
                            None
                        }
                    });
                let mut tokens = BTreeMap::new();
                if let Some(tokens_obj) = entry_obj.get("tokens").and_then(Value::as_object) {
                    for (path, val) in tokens_obj {
                        let Some(info) = token_info(path) else {
                            continue;
                        };
                        if let Some(parsed) = parse_token_value(info.kind, val) {
                            tokens.insert(path.clone(), parsed);
                        }
                    }
                }
                let ov = ThemeOverride { appearance, tokens };
                if !ov.is_empty() {
                    themes.insert(theme_id.clone(), ov);
                }
            }
        }
        Ok(Self { themes })
    }

    /// Serializes the overrides as pretty JSON.
    pub fn to_json_pretty(&self) -> Result<String> {
        let mut themes_map = Map::new();
        for (theme_id, ov) in &self.themes {
            if ov.is_empty() {
                continue;
            }
            let mut entry_map = Map::new();
            if let Some(appearance) = ov.appearance {
                entry_map.insert(
                    "appearance".into(),
                    Value::String(appearance.label().to_string()),
                );
            }
            if !ov.tokens.is_empty() {
                let mut tokens_map = Map::new();
                for (path, val) in &ov.tokens {
                    let json_val = match val {
                        TokenValue::Color(c) => Value::String(c.to_hex()),
                        TokenValue::Number(n) => number_value(*n),
                    };
                    tokens_map.insert(path.clone(), json_val);
                }
                entry_map.insert("tokens".into(), Value::Object(tokens_map));
            }
            themes_map.insert(theme_id.clone(), Value::Object(entry_map));
        }

        let mut root = Map::new();
        root.insert("version".into(), Value::from(OVERRIDES_VERSION));
        root.insert("themes".into(), Value::Object(themes_map));
        serde_json::to_string_pretty(&Value::Object(root))
            .context("serialize theme overrides JSON")
    }

    pub fn is_empty(&self) -> bool {
        self.themes.is_empty()
    }

    pub fn get(&self, theme_id: &str) -> Option<&ThemeOverride> {
        self.themes.get(theme_id)
    }

    pub fn has_override(&self, theme_id: &str) -> bool {
        self.themes.contains_key(theme_id)
    }

    /// Inserts or removes (when `ov.is_empty()`) the override for `theme_id`.
    /// Returns `true` if the stored state changed.
    pub fn set(&mut self, theme_id: impl Into<String>, ov: ThemeOverride) -> bool {
        let id = theme_id.into();
        if ov.is_empty() {
            return self.themes.remove(&id).is_some();
        }
        if self.themes.get(&id) == Some(&ov) {
            return false;
        }
        self.themes.insert(id, ov);
        true
    }

    /// Computes the diff from `base` to `current` and updates `theme_id`'s stored override.
    /// Returns `true` if the stored state changed.
    pub fn update_from_diff(&mut self, theme_id: &str, base: &Theme, current: &Theme) -> bool {
        let diff = ThemeOverride::diff(base, current);
        self.set(theme_id, diff)
    }

    /// Clears any override stored for `theme_id`. Returns `true` if one existed.
    pub fn clear(&mut self, theme_id: &str) -> bool {
        self.themes.remove(theme_id).is_some()
    }

    /// Applies any stored override for `theme_id` onto `base`, or returns a clone of `base`.
    pub fn apply_to(&self, theme_id: &str, base: &Theme) -> Theme {
        match self.themes.get(theme_id) {
            Some(ov) => ov.applied(base),
            None => base.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::FrameRuleInputs;

    #[test]
    fn diff_captures_changed_tokens_appearance_and_frame_rules_only() {
        let base = Theme::duckx_dark();
        let mut edited = base.clone();
        edited.appearance = Appearance::Light;
        edited.set_accent(Color::hex(0x56cfe1));
        edited.panel.opacity = 0.72;
        edited.set_frame_rules(FrameRuleInputs {
            small_radius: 8.0,
            medium_padding: 6.0,
            large_padding: 12.0,
            radius_min: 3.0,
        });
        // Sub-epsilon noise must be ignored.
        edited.panel.blur += 1e-5;

        let diff = ThemeOverride::diff(&base, &edited);
        assert!(!diff.is_empty());
        assert_eq!(diff.appearance, Some(Appearance::Light));
        assert_eq!(
            diff.tokens.get("accent"),
            Some(&TokenValue::Color(Color::hex(0x56cfe1)))
        );
        assert_eq!(
            diff.tokens.get("panel.opacity"),
            Some(&TokenValue::Number(0.72))
        );
        assert_eq!(
            diff.tokens.get("frame.small.radius"),
            Some(&TokenValue::Number(8.0))
        );
        assert_eq!(
            diff.tokens.get("frame.large.radius"),
            Some(&TokenValue::Number(26.0))
        );
        assert!(!diff.tokens.contains_key("panel.blur"));
        assert!(!diff.tokens.contains_key("canvas.bg"));
    }

    #[test]
    fn apply_to_preserves_upstream_changes_for_untouched_tokens() {
        let base_v1 = Theme::duckx_dark();
        let mut edited = base_v1.clone();
        edited.set_accent(Color::hex(0x56cfe1));
        edited.panel.opacity = 0.65;

        let mut cache = ThemeOverrides::default();
        assert!(cache.update_from_diff("builtin:duckx-dark", &base_v1, &edited));

        // Simulate an upstream built-in update to an untouched token (`canvas.bg`).
        let mut base_v2 = base_v1;
        let new_canvas = Color::hex(0x10121a);
        base_v2.canvas.bg = new_canvas;

        let merged = cache.apply_to("builtin:duckx-dark", &base_v2);
        assert_eq!(merged.accent, Color::hex(0x56cfe1));
        assert_eq!(merged.panel.opacity, 0.65);
        assert_eq!(merged.canvas.bg, new_canvas);
    }

    #[test]
    fn save_and_load_round_trip_and_prunes_empty_diff() {
        let dir = std::env::temp_dir().join(format!("duckx-overrides-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("theme_overrides.json");

        let base = Theme::duckx_light();
        let mut edited = base.clone();
        edited.set_accent(Color::hex(0xff7f6e));
        edited.panel.blur = 18.5;

        let mut cache = ThemeOverrides::default();
        assert!(cache.update_from_diff("builtin:duckx-light", &base, &edited));
        assert!(!cache.update_from_diff("builtin:duckx-light", &base, &edited));
        cache.save(&path).unwrap();

        let reloaded = ThemeOverrides::load(&path);
        assert_eq!(reloaded, cache);
        let applied = reloaded.apply_to("builtin:duckx-light", &base);
        assert_eq!(applied.accent, Color::hex(0xff7f6e));
        assert_eq!(applied.panel.blur, 18.5);
        assert!(ThemeOverride::diff(&base, &applied).tokens.contains_key("accent"));

        // Reverting back to base prunes the entry.
        assert!(cache.update_from_diff("builtin:duckx-light", &base, &base));
        assert!(!cache.has_override("builtin:duckx-light"));
        assert!(cache.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn from_json_ignores_unknown_and_invalid_tokens_and_rejects_future_version() {
        let json = r##"{
            "version": 1,
            "themes": {
                "builtin:duckx-dark": {
                    "appearance": "Light",
                    "tokens": {
                        "accent": "#56cfe1",
                        "panel.opacity": 0.88,
                        "nonexistent.token": "#ffffff",
                        "canvas.bg": 42,
                        "panel.blur": "not-a-number"
                    }
                },
                "builtin:empty": {
                    "tokens": {
                        "nonexistent.token": 1
                    }
                }
            }
        }"##;
        let parsed = ThemeOverrides::from_json(json).unwrap();
        let ov = parsed.get("builtin:duckx-dark").unwrap();
        assert_eq!(ov.appearance, Some(Appearance::Light));
        assert_eq!(ov.tokens.len(), 2);
        assert_eq!(
            ov.tokens.get("accent"),
            Some(&TokenValue::Color(Color::hex(0x56cfe1)))
        );
        assert_eq!(ov.tokens.get("panel.opacity"), Some(&TokenValue::Number(0.88)));
        assert!(!parsed.has_override("builtin:empty"));

        let future = r#"{ "version": 99, "themes": {} }"#;
        assert!(ThemeOverrides::from_json(future).is_err());
    }
}
