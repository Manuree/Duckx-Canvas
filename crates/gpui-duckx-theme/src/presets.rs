//! Built-in theme presets (DESIGN.md §6.5).
//!
//! At runtime every `assets/themes/*.json` file is a built-in theme. Adding or
//! editing a file there is enough — nothing in this module has to be updated.
//! [`BUILTIN_SOURCES`] is only the embedded fallback used when that folder is
//! missing or contains no valid theme.

use std::path::{Path, PathBuf};

use crate::color::Color;
use crate::io::{LoadWarning, load_theme_file, parse_theme};
use crate::tokens::Theme;

/// Canonical 27-color Accent & Palette set (DESIGN.md §6.5, `assets/colors/duckx-palettes.json`).
pub const ACCENT_PALETTE: [u32; 27] = [
    // Neutrals (6)
    0xffffff, 0x40434c, 0x6b6e78, 0xf2f2f7, 0xe5e5ea, 0xd8d8dc,
    // Catppuccin pastels (13)
    0xf5e0dc, 0xf2cdcd, 0xf5c2e7, 0xcba6f7, 0xf38ba8, 0xfab387, 0xf9e2af, 0xa6e3a1, 0x94e2d5,
    0x89dceb, 0x74c7ec, 0x89b4fa, 0xb4befe, // Vivid set (8)
    0xff7f6e, 0xff9f43, 0xffbf69, 0xb8de6f, 0x5dd39e, 0x56cfe1, 0x5a67d8, 0xc77dff,
];

/// Returns all 27 Accent palette colors as [`Color`] values.
pub fn accent_palette() -> [Color; 27] {
    ACCENT_PALETTE.map(Color::hex)
}

/// Embedded fallback `(file stem, JSON source)` used when `assets/themes/` cannot be read.
///
/// The running app does not consult this list to decide which themes exist.
/// Drop a new `*.json` into `assets/themes/` instead of editing this array.
pub const BUILTIN_SOURCES: &[(&str, &str)] = &[
    (
        "duckx-light",
        include_str!("../../../assets/themes/duckx-light.json"),
    ),
    (
        "duckx-dark",
        include_str!("../../../assets/themes/duckx-dark.json"),
    ),
    (
        "duckx-dark-deep",
        include_str!("../../../assets/themes/duckx-dark-deep.json"),
    ),
    (
        "catppuccin-mocha",
        include_str!("../../../assets/themes/catppuccin-mocha.json"),
    ),
];

/// Stock filenames kept ahead of any extra `assets/themes/*.json` file.
const PREFERRED_BUILTIN_ORDER: &[&str] = &[
    "duckx-light",
    "duckx-dark",
    "duckx-dark-deep",
    "catppuccin-mocha",
];

/// One built-in theme JSON that failed to load while scanning `assets/themes/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BuiltinScanIssue {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub(crate) struct LoadedBuiltin {
    pub stem: String,
    pub path: Option<PathBuf>,
    pub theme: Theme,
    pub warnings: Vec<LoadWarning>,
}

/// `assets/themes` beside the executable, then under the working directory or
/// an ancestor, then walking up from this crate. `None` when no folder exists.
pub fn builtin_themes_dir() -> Option<PathBuf> {
    fn themes_in(root: &Path) -> Option<PathBuf> {
        let dir = root.join("assets").join("themes");
        dir.is_dir().then_some(dir)
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && let Some(found) = themes_in(dir)
    {
        return Some(found);
    }

    if let Ok(cwd) = std::env::current_dir()
        && let Some(found) = walk_for_themes(&cwd)
    {
        return Some(found);
    }

    walk_for_themes(Path::new(env!("CARGO_MANIFEST_DIR")))
}

fn walk_for_themes(start: &Path) -> Option<PathBuf> {
    let mut cur = Some(start);
    for _ in 0..8 {
        let Some(dir) = cur else {
            break;
        };
        let candidate = dir.join("assets").join("themes");
        if candidate.is_dir() {
            return Some(candidate);
        }
        cur = dir.parent();
    }
    None
}

fn builtin_order_key(stem: &str) -> (usize, String) {
    let rank = PREFERRED_BUILTIN_ORDER
        .iter()
        .position(|name| name.eq_ignore_ascii_case(stem))
        .unwrap_or(PREFERRED_BUILTIN_ORDER.len());
    (rank, stem.to_ascii_lowercase())
}

/// Reads every `*.json` theme in `dir`. Invalid files are skipped and reported.
pub(crate) fn scan_themes_dir(dir: &Path) -> (Vec<LoadedBuiltin>, Vec<BuiltinScanIssue>) {
    let mut found = Vec::new();
    let mut issues = Vec::new();
    let read_dir = match std::fs::read_dir(dir) {
        Ok(read_dir) => read_dir,
        Err(err) => {
            issues.push(BuiltinScanIssue {
                path: dir.to_path_buf(),
                reason: format!("reading {}: {err}", dir.display()),
            });
            return (Vec::new(), issues);
        }
    };

    for item in read_dir.flatten() {
        let path = item.path();
        if !path.is_file() {
            continue;
        }
        let is_json = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
        if !is_json {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            issues.push(BuiltinScanIssue {
                path: path.clone(),
                reason: "theme filename is not valid UTF-8".to_string(),
            });
            continue;
        };
        let stem = stem.trim();
        if stem.is_empty() {
            issues.push(BuiltinScanIssue {
                path,
                reason: "theme filename is empty".to_string(),
            });
            continue;
        }
        found.push((stem.to_string(), path));
    }

    found.sort_by(|a, b| builtin_order_key(&a.0).cmp(&builtin_order_key(&b.0)));

    let mut loaded = Vec::new();
    for (stem, path) in found {
        match load_theme_file(&path) {
            Ok(load) => loaded.push(LoadedBuiltin {
                stem,
                path: Some(path),
                theme: load.theme,
                warnings: load.warnings,
            }),
            Err(err) => issues.push(BuiltinScanIssue {
                path,
                reason: format!("{err:#}"),
            }),
        }
    }
    (loaded, issues)
}

fn embedded_builtins() -> Vec<LoadedBuiltin> {
    BUILTIN_SOURCES
        .iter()
        .map(|(stem, src)| {
            let load = parse_theme(src)
                .unwrap_or_else(|err| panic!("bundled theme `{stem}` failed to parse: {err}"));
            LoadedBuiltin {
                stem: (*stem).to_string(),
                path: None,
                theme: load.theme,
                warnings: load.warnings,
            }
        })
        .collect()
}

/// Embedded copies of the stock presets. Disk themes are not included.
#[cfg(test)]
pub(crate) fn embedded_builtin_presets() -> Vec<Theme> {
    embedded_builtins()
        .into_iter()
        .map(|item| item.theme)
        .collect()
}

pub(crate) fn embedded_source(stem: &str) -> Option<&'static str> {
    BUILTIN_SOURCES
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(stem))
        .map(|(_, src)| *src)
}

/// Built-in themes in display order.
///
/// Prefers every valid `assets/themes/*.json`. Falls back to [`BUILTIN_SOURCES`]
/// when that folder is missing or has no theme that parses.
pub(crate) fn load_builtin_themes() -> (Vec<LoadedBuiltin>, Vec<BuiltinScanIssue>) {
    if let Some(dir) = builtin_themes_dir() {
        let (loaded, issues) = scan_themes_dir(&dir);
        if !loaded.is_empty() {
            return (loaded, issues);
        }
        return (embedded_builtins(), issues);
    }
    (embedded_builtins(), Vec::new())
}

/// All built-in presets, in display order.
pub fn builtin_presets() -> Vec<Theme> {
    load_builtin_themes()
        .0
        .into_iter()
        .map(|item| item.theme)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::tokens::Appearance;

    #[test]
    fn presets_load_without_warnings() {
        for (id, src) in BUILTIN_SOURCES {
            let load = parse_theme(src).unwrap();
            assert!(load.warnings.is_empty(), "{id}: {:?}", load.warnings);
            assert!(load.theme.frame.is_valid(), "{id}: frame tokens");
        }
    }

    #[test]
    fn discovered_builtins_keep_stock_themes_first() {
        let (loaded, _) = load_builtin_themes();
        let stems: Vec<_> = loaded.iter().map(|item| item.stem.as_str()).collect();
        assert!(
            stems.len() >= BUILTIN_SOURCES.len(),
            "expected at least the stock presets, got {stems:?}"
        );
        assert_eq!(stems[0], "duckx-light");
        assert_eq!(stems[1], "duckx-dark");
        for (stem, _) in BUILTIN_SOURCES {
            assert!(
                stems.contains(stem),
                "missing stock theme `{stem}` in {stems:?}"
            );
        }
        let light = loaded
            .iter()
            .find(|item| item.stem == "duckx-light")
            .unwrap();
        let dark = loaded
            .iter()
            .find(|item| item.stem == "duckx-dark")
            .unwrap();
        assert_eq!(light.theme.appearance, Appearance::Light);
        assert_eq!(dark.theme.appearance, Appearance::Dark);
        assert!(
            light.path.is_some(),
            "duckx-light should load from assets/themes"
        );
    }

    #[test]
    fn extra_json_in_themes_dir_is_a_builtin_without_rust_registration() {
        let dir =
            std::env::temp_dir().join(format!("gpui_duckx_builtin_scan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut alpha = Theme::base(Appearance::Dark);
        alpha.name = "Alpha Extra".into();
        crate::io::save_theme_file(&alpha, dir.join("alpha-extra.json")).unwrap();

        let mut zed = Theme::base(Appearance::Light);
        zed.name = "Zed Extra".into();
        crate::io::save_theme_file(&zed, dir.join("zed-extra.json")).unwrap();

        let mut duckx_dark = Theme::base(Appearance::Dark);
        duckx_dark.name = "Duckx Dark".into();
        crate::io::save_theme_file(&duckx_dark, dir.join("duckx-dark.json")).unwrap();

        std::fs::write(dir.join("broken.json"), "{").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();

        let (loaded, issues) = scan_themes_dir(&dir);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(issues.len(), 1);
        assert!(issues[0].path.ends_with("broken.json"));
        let stems: Vec<_> = loaded.iter().map(|item| item.stem.as_str()).collect();
        assert_eq!(stems, vec!["duckx-dark", "alpha-extra", "zed-extra"]);
        assert!(
            !BUILTIN_SOURCES
                .iter()
                .any(|(stem, _)| *stem == "alpha-extra"),
            "the extra theme must not need a Rust registration entry"
        );
        assert_eq!(loaded[1].theme.name, "Alpha Extra");
        assert!(loaded[1].path.is_some());
    }

    /// DESIGN.md §10: body text ≥ 4.5:1 on panels and the canvas, for every stock preset.
    #[test]
    fn presets_pass_text_contrast() {
        for t in embedded_builtin_presets() {
            for (label, bg) in [
                ("panel", t.panel_surface().over(t.canvas.bg)),
                ("canvas", t.canvas.bg),
                ("modal", t.modal_surface().over(t.canvas.bg)),
            ] {
                let r = Color::contrast_ratio(t.text.primary, bg);
                assert!(r >= 4.5, "{} text.primary on {label}: {r:.2}", t.name);
                let r = Color::contrast_ratio(t.text.secondary, bg);
                assert!(r >= 3.0, "{} text.secondary on {label}: {r:.2}", t.name);
            }
        }
    }

    #[test]
    fn accent_palette_matches_json() {
        assert_eq!(ACCENT_PALETTE.len(), 27);
        let raw: serde_json::Value =
            serde_json::from_str(include_str!("../../../assets/colors/duckx-palettes.json"))
                .unwrap();
        let json_colors: Vec<Color> = raw["colors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| Color::from_hex(v.as_str().unwrap()).unwrap())
            .collect();
        assert_eq!(json_colors, accent_palette());
    }

    #[test]
    fn duckx_presets_pass_extended_wcag() {
        let duckx_presets: Vec<_> = BUILTIN_SOURCES
            .iter()
            .filter(|(id, _)| id.starts_with("duckx-"))
            .map(|(id, src)| (*id, parse_theme(src).unwrap().theme))
            .collect();
        assert_eq!(duckx_presets.len(), 3);

        for (id, t) in duckx_presets {
            let panel_bg = t.panel_surface_with_blur_fallback().over(t.canvas.bg);
            let modal_bg = t.modal_surface().over(t.canvas.bg);
            let surfaces = [
                ("canvas", t.canvas.bg),
                ("panel", panel_bg),
                ("modal", modal_bg),
                ("field", t.field.bg),
                ("snackbar", t.snackbar_bg),
            ];
            let foregrounds = [
                ("text.primary", t.text.primary),
                ("button.idle_fg", t.button.idle_fg),
                ("button.danger_fg", t.button.danger_fg),
                ("node.driven_fg", t.node.driven_fg),
            ];

            for (fg_name, fg) in foregrounds {
                for (bg_name, bg) in surfaces {
                    let r = Color::contrast_ratio(fg, bg);
                    assert!(
                        r >= 4.5,
                        "{id}: {fg_name} on {bg_name} contrast {r:.2} < 4.5"
                    );
                }
            }

            let danger_hover_r =
                Color::contrast_ratio(t.button.danger_hover_fg, t.button.danger_hover_bg);
            assert!(
                danger_hover_r >= 4.5,
                "{id}: danger_hover_fg on danger_hover_bg {danger_hover_r:.2} < 4.5"
            );
            let danger_active_r =
                Color::contrast_ratio(t.button.danger_active_fg, t.button.danger_active_bg);
            assert!(
                danger_active_r >= 4.5,
                "{id}: danger_active_fg on danger_active_bg {danger_active_r:.2} < 4.5"
            );

            for (status_name, color) in [
                ("status.success", t.status.success),
                ("status.warning", t.status.warning),
                ("status.error", t.status.error),
                ("status.info", t.status.info),
            ] {
                let r = Color::contrast_ratio(color, t.snackbar_bg);
                assert!(r >= 3.0, "{id}: {status_name} on snackbar {r:.2} < 3.0");
            }

            let sb_r = Color::contrast_ratio(t.scrollbar.thumb, t.scrollbar.track);
            assert!(
                sb_r >= 3.0,
                "{id}: scrollbar.thumb on track {sb_r:.2} < 3.0"
            );

            assert_ne!(
                t.button.active_fg, t.accent,
                "{id}: button.active_fg must not equal accent"
            );
            let active_btn_bg = t.button_active_bg().over(panel_bg);
            let active_fg_r = Color::contrast_ratio(t.button.active_fg, active_btn_bg);
            assert!(
                active_fg_r >= 4.5,
                "{id}: button.active_fg on active button {active_fg_r:.2} < 4.5"
            );
        }
    }
}
