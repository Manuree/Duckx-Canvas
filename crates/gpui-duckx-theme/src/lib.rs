//! # gpui-duckx-theme
//!
//! Platform-agnostic design tokens for the `gpui-duckx` UI kit (no UI framework dependency):
//!
//! - [`Theme`] — every color, opacity, elevation, typography and motion token
//! - [`FrameTokens`] — the Frame System and the Nested Curves rule
//!   (`R_outer = R_inner + padding`, DESIGN.md §3)
//! - [`Density`] / [`ControlSizes`] — Desktop vs Touch control geometry
//! - [`io`] — `duckx-theme` v2 JSON load/save with fallbacks
//! - [`catalog`] — built-in vs user theme discovery, duplicate, rename, delete, save/reload
//! - [`presets`] — built-in themes from `assets/themes/*.json`, with an embedded fallback

pub mod catalog;
pub mod color;
pub mod config;
pub mod frame;
pub mod gradient;
pub mod io;
pub mod overrides;
pub mod palette;
pub mod presets;
pub mod scale;
pub mod tokens;

pub use catalog::{CatalogIssue, ThemeCatalog, ThemeEntry, ThemeSource, slugify_theme_name};
pub use color::{Color, ColorParseError};
pub use config::{
    AppConfig, DEFAULT_CAMERA_SMOOTHNESS, GridStyle, MotionPreference, sanitize_camera_smoothness,
};
pub use frame::{FrameRuleInputs, FrameSpec, FrameTier, FrameTokens, FrameViolation};
pub use gradient::{
    ColorFill, ConicGradient, DEFAULT_FREEFORM_FALLOFF, DiamondGradient, FreeformGradient,
    FreeformPoint, GradientSpread, GradientStop, LinearGradient, MAX_FREEFORM_FALLOFF,
    MAX_FREEFORM_POINTS, MAX_GRADIENT_STOPS, MIN_FREEFORM_FALLOFF, MIN_FREEFORM_POINTS,
    MIN_GRADIENT_STOPS, RadialGradient, preset_gradients, preset_radial_gradients,
};
pub use io::{
    LoadWarning, ThemeLoad, load_theme_file, parse_theme, save_theme_file, to_json_string,
};
pub use overrides::{ThemeOverride, ThemeOverrides};
pub use palette::{
    UserColorPalette, is_builtin_gradient, is_builtin_palette_color, normalize_palette_color,
    same_palette_color, sanitize_custom_colors, sanitize_custom_gradients,
};
pub use presets::{ACCENT_PALETTE, accent_palette, builtin_presets, builtin_themes_dir};
pub use scale::{ControlSizes, Density, layout};
pub use tokens::{
    Appearance, Elevation, Motion, MotionDuration, NodeTokens, ShadowSpec, SocketColors,
    SocketStackTokens, TOKENS, TextSize, Theme, ThemeSwatches, TokenInfo, TokenKind, TokenValue,
    VectorAxisColors, token_info,
};

/// Default UI sans-serif family (DESIGN.md §5).
pub const UI_FONT_FAMILY: &str = "Google Sans";

/// Monospace family for code / ASCII content (DESIGN.md §5).
pub const MONO_FONT_FAMILY: &str = "CaskaydiaMono Nerd Font Mono";
