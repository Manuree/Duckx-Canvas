//! Theme file I/O (`kind: "duckx-theme"`, `version: 2`).
//!
//! Files are nested JSON objects that flatten to the dotted token paths in
//! [`crate::tokens::TOKENS`]. Loading starts from [`Theme::base`] for the file's
//! `type`, applies every known key, then fills missing keys from the fallback rules
//! in DESIGN.md §6.6. Unknown keys are reported, never fatal.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use serde_json::{Map, Value};

use crate::color::Color;
use crate::tokens::{Appearance, TOKENS, Theme, TokenKind, TokenValue, token_info};

pub const THEME_KIND: &str = "duckx-theme";
pub const THEME_VERSION: u64 = 2;

/// Missing-token fallbacks: `(target, source)`. Applied in order, only when the
/// target key is absent from the file (DESIGN.md §6.6).
pub const FALLBACKS: &[(&str, &str)] = &[
    ("panel.border", "border"),
    ("modal.bg", "panel.bg"),
    ("modal.opacity", "panel.opacity"),
    ("modal.border", "panel.border"),
    ("modal.border_opacity", "panel.border_opacity"),
    ("floating.border", "border"),
    ("titlebar.button_hover_bg", "border"),
    ("button.border_idle", "button.bg"),
    ("button.border_hover", "button.hover_bg"),
    ("button.border_active", "button.active_bg"),
    ("button.danger_border_idle", "button.danger_fg"),
    ("button.danger_border_hover", "button.danger_hover_bg"),
    ("text.active", "accent"),
    ("switch.active_bg", "accent"),
    ("slider.active_bg", "accent"),
    ("handle.handle_color", "accent"),
    ("node.wire", "accent"),
    ("node.wire_preview", "accent"),
    ("node.socket_stack.bg", "panel.bg"),
    ("node.socket_stack.border", "panel.border"),
    ("node.socket_stack.active_border", "handle.handle_border"),
];

#[derive(Clone, Debug, PartialEq)]
pub enum LoadWarning {
    UnknownKey(String),
    InvalidValue { path: String, reason: String },
}

impl std::fmt::Display for LoadWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadWarning::UnknownKey(k) => write!(f, "unknown token `{k}` ignored"),
            LoadWarning::InvalidValue { path, reason } => write!(f, "`{path}`: {reason}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ThemeLoad {
    pub theme: Theme,
    pub warnings: Vec<LoadWarning>,
}

fn flatten(prefix: &str, value: &Value, out: &mut BTreeMap<String, Value>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(&path, v, out);
            }
        }
        other => {
            out.insert(prefix.to_string(), other.clone());
        }
    }
}

fn parse_value(kind: TokenKind, v: &Value) -> std::result::Result<TokenValue, String> {
    match kind {
        TokenKind::Color => {
            let s = v.as_str().ok_or("expected a hex color string")?;
            Color::from_hex(s)
                .map(TokenValue::Color)
                .map_err(|e| e.to_string())
        }
        TokenKind::Number => v
            .as_f64()
            .map(|n| TokenValue::Number(n as f32))
            .ok_or_else(|| "expected a number".to_string()),
    }
}

/// Parses a theme document.
pub fn parse_theme(json: &str) -> Result<ThemeLoad> {
    let root: Value = serde_json::from_str(json).context("theme file is not valid JSON")?;
    let obj = root
        .as_object()
        .context("theme file must be a JSON object")?;

    if let Some(kind) = obj.get("kind").and_then(Value::as_str)
        && kind != THEME_KIND
    {
        bail!("not a Duckx theme (kind = `{kind}`)");
    }
    let version = obj.get("version").and_then(Value::as_u64).unwrap_or(1);
    if version > THEME_VERSION {
        bail!("theme version {version} is newer than supported ({THEME_VERSION})");
    }
    let body = obj
        .get("theme")
        .and_then(Value::as_object)
        .context("missing `theme` object")?;

    let appearance = match body.get("type").and_then(Value::as_str) {
        Some(t) if t.eq_ignore_ascii_case("dark") => Appearance::Dark,
        _ => Appearance::Light,
    };
    let mut theme = Theme::base(appearance);
    theme.name = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Untitled")
        .to_string();

    let mut flat = BTreeMap::new();
    for (k, v) in body {
        if k == "type" || k == "name" {
            continue;
        }
        flatten(k, v, &mut flat);
    }

    let mut warnings = Vec::new();
    for (path, value) in &flat {
        match token_info(path) {
            Some(info) => match parse_value(info.kind, value) {
                Ok(v) => {
                    theme.set(path, v);
                }
                Err(reason) => warnings.push(LoadWarning::InvalidValue {
                    path: path.clone(),
                    reason,
                }),
            },
            None => warnings.push(LoadWarning::UnknownKey(path.clone())),
        }
    }

    for (target, source) in FALLBACKS {
        if !flat.contains_key(*target)
            && let Some(v) = theme.get(source)
        {
            theme.set(target, v);
        }
    }

    // If a theme file provides only the Global Frame System rule inputs and omits
    // derived outer radii, auto-derive them via Nested Curves (R_outer = R_inner + padding).
    let has_frame_rule_input = flat.contains_key("frame.small.radius")
        || flat.contains_key("frame.medium.padding")
        || flat.contains_key("frame.large.padding")
        || flat.contains_key("frame.radius_min");
    if has_frame_rule_input {
        if !flat.contains_key("frame.medium.radius") {
            theme.frame.medium.radius =
                theme.frame.small.radius.max(theme.frame.radius_min) + theme.frame.medium.padding;
        }
        if !flat.contains_key("frame.large.radius") {
            theme.frame.large.radius = theme.frame.medium.radius + theme.frame.large.padding;
        }
    }

    Ok(ThemeLoad { theme, warnings })
}

fn number_value(n: f32) -> Value {
    // Keep whole numbers as integers-with-.0 and trim float noise (0.95000001 → 0.95).
    let rounded = (n as f64 * 10_000.0).round() / 10_000.0;
    serde_json::Number::from_f64(rounded)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn insert_path(map: &mut Map<String, Value>, path: &str, value: Value) {
    match path.split_once('.') {
        None => {
            map.insert(path.to_string(), value);
        }
        Some((head, rest)) => {
            let child = map
                .entry(head.to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(child) = child {
                insert_path(child, rest, value);
            }
        }
    }
}

/// Serializes every token as a nested `duckx-theme` v2 document.
pub fn to_json_value(theme: &Theme) -> Value {
    let mut body = Map::new();
    body.insert("name".into(), Value::String(theme.name.clone()));
    body.insert(
        "type".into(),
        Value::String(theme.appearance.label().to_string()),
    );
    for info in TOKENS {
        let v = match theme.get(info.path) {
            Some(TokenValue::Color(c)) => Value::String(c.to_hex()),
            Some(TokenValue::Number(n)) => number_value(n),
            None => continue,
        };
        insert_path(&mut body, info.path, v);
    }
    let mut root = Map::new();
    root.insert("version".into(), Value::from(THEME_VERSION));
    root.insert("kind".into(), Value::String(THEME_KIND.into()));
    root.insert("theme".into(), Value::Object(body));
    Value::Object(root)
}

pub fn to_json_string(theme: &Theme) -> String {
    serde_json::to_string_pretty(&to_json_value(theme)).expect("theme JSON is always serializable")
}

pub fn load_theme_file(path: impl AsRef<Path>) -> Result<ThemeLoad> {
    let path = path.as_ref();
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse_theme(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn save_theme_file(theme: &Theme, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(path, to_json_string(theme))
        .with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_load_round_trip() {
        let mut t = Theme::duckx_dark();
        t.name = "Round Trip".into();
        t.frame.small.radius = 4.0;
        t.accent = Color::hex(0x3a86ff);
        t.vector.x = Color::hex(0xff5566);
        let load = parse_theme(&to_json_string(&t)).unwrap();
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.theme, t);
    }

    #[test]
    fn fallbacks_fill_missing_keys() {
        let json = r##"{ "version": 2, "kind": "duckx-theme", "theme": {
            "type": "Dark", "name": "Partial", "accent": "#89b4fa",
            "border": "#313244", "panel": { "bg": "#181825", "opacity": 1 } } }"##;
        let t = parse_theme(json).unwrap().theme;
        assert_eq!(t.modal.bg, Color::hex(0x181825));
        assert_eq!(t.floating.border, Color::hex(0x313244));
        assert_eq!(t.switch_active_bg, Color::hex(0x89b4fa));
        assert_eq!(t.node.socket_stack.bg, Color::hex(0x181825));
        assert_eq!(t.node.socket_stack.border, Color::hex(0x313244));
        assert_eq!(t.vector, Theme::base(Appearance::Dark).vector);
        assert_eq!(t.appearance, Appearance::Dark);
    }

    #[test]
    fn reports_unknown_and_invalid() {
        let json = r##"{ "version": 2, "kind": "duckx-theme", "theme": {
            "accent": 12, "mystery": { "token": "#fff" } } }"##;
        let load = parse_theme(json).unwrap();
        assert_eq!(load.warnings.len(), 2);
    }

    #[test]
    fn rejects_foreign_documents() {
        assert!(parse_theme(r#"{ "kind": "other", "theme": {} }"#).is_err());
        assert!(parse_theme(r#"{ "kind": "duckx-theme", "version": 99, "theme": {} }"#).is_err());
    }

    #[test]
    fn partial_frame_rules_auto_derive_outer_radii() {
        let json = r##"{
            "version": 2,
            "kind": "duckx-theme",
            "theme": {
                "type": "Dark",
                "name": "Custom Frame Rules",
                "frame": {
                    "radius_min": 3,
                    "small": { "radius": 8 },
                    "medium": { "padding": 6 },
                    "large": { "padding": 10 }
                }
            }
        }"##;
        let load = parse_theme(json).unwrap();
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert!(load.theme.frame.is_valid());
        assert_eq!(load.theme.frame.small.radius, 8.0);
        assert_eq!(load.theme.frame.medium.padding, 6.0);
        assert_eq!(load.theme.frame.medium.radius, 14.0);
        assert_eq!(load.theme.frame.large.padding, 10.0);
        assert_eq!(load.theme.frame.large.radius, 24.0);
    }
}
