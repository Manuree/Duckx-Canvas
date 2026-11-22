//! Built-in theme presets (DESIGN.md §6.5), embedded from `assets/themes/`.

use crate::color::Color;
use crate::io::parse_theme;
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

/// `(file stem, JSON source)` for every bundled preset.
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

/// All bundled presets, in display order.
pub fn builtin_presets() -> Vec<Theme> {
    BUILTIN_SOURCES
        .iter()
        .map(|(id, src)| match parse_theme(src) {
            Ok(load) => load.theme,
            // Bundled files are covered by tests; never take the app down over one.
            Err(_) => panic!("bundled theme `{id}` failed to parse"),
        })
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
    fn duckx_files_match_code_base() {
        let presets = builtin_presets();
        assert_eq!(presets[0], Theme::base(Appearance::Light));
        assert_eq!(presets[1], Theme::base(Appearance::Dark));
    }

    /// DESIGN.md §10: body text ≥ 4.5:1 on panels and the canvas, for every preset.
    #[test]
    fn presets_pass_text_contrast() {
        for t in builtin_presets() {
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
