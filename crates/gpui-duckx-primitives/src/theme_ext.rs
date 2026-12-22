//! Theme conversions, global theme context, interaction states, and filesystem assets.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use gpui::{
    App, AssetSource, BoxShadow, Global, Hsla, Result, Rgba, SharedString, hsla, point, px,
};
use gpui_duckx_theme::{Color, Density, Elevation, ShadowSpec, Theme};

/// Converts a framework-agnostic [`Color`] into GPUI [`Rgba`].
pub fn to_rgba(c: Color) -> Rgba {
    Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

/// Converts a framework-agnostic [`Color`] into GPUI [`Hsla`].
pub fn to_hsla(c: Color) -> Hsla {
    to_rgba(c).into()
}

/// Converts a [`ShadowSpec`] into a GPUI [`BoxShadow`].
pub fn shadow_from_spec(spec: ShadowSpec) -> BoxShadow {
    BoxShadow {
        color: to_hsla(spec.color),
        offset: point(px(spec.x), px(spec.y)),
        blur_radius: px(spec.blur),
        spread_radius: px(0.0),
        inset: false,
    }
}

/// Returns GPUI drop shadows for the requested [`Elevation`] tier.
pub fn elevation_shadows(theme: &Theme, elevation: Elevation) -> Vec<BoxShadow> {
    if theme.panel_shadow_opacity <= 0.0 {
        return Vec::new();
    }
    vec![shadow_from_spec(theme.shadow(elevation))]
}

/// Active theme + density registered as a GPUI [`Global`].
#[derive(Clone, Debug)]
pub struct UiTheme {
    pub theme: Theme,
    pub density: Density,
}

impl Global for UiTheme {}

impl Default for UiTheme {
    fn default() -> Self {
        Self {
            theme: Theme::duckx_light(),
            density: Density::Desktop,
        }
    }
}

/// Updates the global [`UiTheme`] so every primitive picks it up on next render.
pub fn set_ui_theme(cx: &mut App, theme: Theme, density: Density) {
    cx.set_global(UiTheme { theme, density });
}

/// Reads the active [`Theme`] and [`Density`], falling back to Duckx Light / Desktop.
pub fn ui_theme(cx: &App) -> (Theme, Density) {
    cx.try_global::<UiTheme>()
        .map(|g| (g.theme.clone(), g.density))
        .unwrap_or_else(|| (Theme::duckx_light(), Density::Desktop))
}

/// Resolves optional component overrides against the global [`UiTheme`].
pub fn resolve_theme(
    cx: &App,
    theme_override: Option<Theme>,
    density_override: Option<Density>,
) -> (Theme, Density) {
    let (global_theme, global_density) = ui_theme(cx);
    (
        theme_override.unwrap_or(global_theme),
        density_override.unwrap_or(global_density),
    )
}

/// Canonical interaction states (DESIGN.md §8).
///
/// Components respond to live hover/press automatically, and also accept
/// `.force_state(Some(...))` so the Storybook can showcase every state side-by-side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InteractionState {
    Idle,
    Hover,
    Active,
    Disabled,
    Danger,
    Driven,
}

impl InteractionState {
    pub const ALL: [InteractionState; 6] = [
        InteractionState::Idle,
        InteractionState::Hover,
        InteractionState::Active,
        InteractionState::Disabled,
        InteractionState::Danger,
        InteractionState::Driven,
    ];

    pub fn label(self) -> &'static str {
        match self {
            InteractionState::Idle => "Idle",
            InteractionState::Hover => "Hover",
            InteractionState::Active => "Active",
            InteractionState::Disabled => "Disabled",
            InteractionState::Danger => "Danger",
            InteractionState::Driven => "Driven",
        }
    }
}

/// Neutral fallback hsla helper for transparent layers.
pub fn transparent_hsla() -> Hsla {
    hsla(0.0, 0.0, 0.0, 0.0)
}

/// Loads local assets (such as Tabler icons in `assets/icons/tabler/`) from disk.
///
/// Searches the working directory, ancestor directories, and the executable directory
/// so binaries run via `cargo run` from any folder can locate `assets/` without
/// embedding third-party SVGs in the repository.
type AssetBytesCache = Arc<RwLock<HashMap<String, Option<Arc<[u8]>>>>>;

#[derive(Clone, Debug)]
pub struct FilesystemAssets {
    roots: Vec<PathBuf>,
    cache: AssetBytesCache,
}

impl Default for FilesystemAssets {
    fn default() -> Self {
        Self::discover()
    }
}

impl FilesystemAssets {
    pub fn discover() -> Self {
        let mut roots = Vec::new();
        if let Ok(cwd) = std::env::current_dir() {
            let mut cur: Option<&Path> = Some(cwd.as_path());
            for _ in 0..5 {
                if let Some(dir) = cur {
                    if dir.join("assets").is_dir() && !roots.contains(&dir.to_path_buf()) {
                        roots.push(dir.to_path_buf());
                    }
                    cur = dir.parent();
                }
            }
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(exe_dir) = exe.parent()
        {
            let p = exe_dir.to_path_buf();
            if p.join("assets").is_dir() && !roots.contains(&p) {
                roots.push(p);
            }
        }
        Self {
            roots,
            cache: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    fn resolve(&self, rel: &str) -> Option<PathBuf> {
        let rel_path = Path::new(rel);
        if rel_path.is_absolute() && rel_path.is_file() {
            return Some(rel_path.to_path_buf());
        }
        for root in &self.roots {
            let candidate = root.join(rel_path);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
}

impl AssetSource for FilesystemAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        if let Ok(guard) = self.cache.read()
            && let Some(cached) = guard.get(path)
        {
            return Ok(cached.as_ref().map(|bytes| Cow::Owned(bytes.to_vec())));
        }
        let loaded = if let Some(full) = self.resolve(path) {
            Some(Arc::<[u8]>::from(std::fs::read(full)?))
        } else {
            None
        };
        if let Ok(mut guard) = self.cache.write() {
            guard.insert(path.to_owned(), loaded.clone());
        }
        Ok(loaded.map(|bytes| Cow::Owned(bytes.to_vec())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = Vec::new();
        let prefix = path.trim_end_matches('/');
        for root in &self.roots {
            let dir = root.join(path);
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    if let Ok(name) = entry.file_name().into_string() {
                        let full = if prefix.is_empty() {
                            name
                        } else {
                            format!("{prefix}/{name}")
                        };
                        let shared = SharedString::from(full);
                        if !items.contains(&shared) {
                            items.push(shared);
                        }
                    }
                }
            }
        }
        Ok(items)
    }
}

/// Default asset directory containing the bundled Google Sans UI font faces.
pub const UI_FONT_DIR: &str = "assets/fonts/Google_Sans";

/// Default asset directory containing the bundled monospace font faces (CaskaydiaMono Nerd Font Mono).
pub const MONO_FONT_DIR: &str = "assets/fonts/CaskaydiaMono";

struct UiFontsLoaded;

impl Global for UiFontsLoaded {}

fn collect_font_bytes(source: &dyn AssetSource, dir: &str) -> Result<Vec<Cow<'static, [u8]>>> {
    let mut paths = source.list(dir).unwrap_or_default();
    paths.sort();
    paths.dedup();
    let mut fonts = Vec::new();
    for path in paths {
        let lower = path.as_ref().to_ascii_lowercase();
        if (lower.ends_with(".ttf") || lower.ends_with(".otf"))
            && let Some(bytes) = source.load(path.as_ref())?
        {
            fonts.push(bytes);
        }
    }
    Ok(fonts)
}

/// Loads bundled UI (`Google Sans`) and monospace (`CaskaydiaMono Nerd Font Mono`) font faces
/// into GPUI's text system once per `App`.
///
/// Queries `cx.asset_source()` first and falls back to [`FilesystemAssets::discover()`]
/// if no fonts are found in the app asset source. Returns the number of registered faces
/// (`0` if already loaded or absent).
pub fn load_ui_fonts(cx: &mut App) -> Result<usize> {
    if cx.try_global::<UiFontsLoaded>().is_some() {
        return Ok(0);
    }
    let mut fonts = collect_font_bytes(cx.asset_source().as_ref(), UI_FONT_DIR)?;
    if fonts.is_empty() {
        let fs = FilesystemAssets::discover();
        fonts = collect_font_bytes(&fs, UI_FONT_DIR)?;
    }
    let mut mono_fonts = collect_font_bytes(cx.asset_source().as_ref(), MONO_FONT_DIR)?;
    if mono_fonts.is_empty() {
        let fs = FilesystemAssets::discover();
        mono_fonts = collect_font_bytes(&fs, MONO_FONT_DIR)?;
    }
    fonts.extend(mono_fonts);
    let count = fonts.len();
    if count > 0 {
        cx.text_system().add_fonts(fonts)?;
        cx.set_global(UiFontsLoaded);
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use gpui::AssetSource;
    use gpui_duckx_theme::{Density, Theme};

    use super::{FilesystemAssets, MONO_FONT_DIR, UI_FONT_DIR, UiTheme};

    #[test]
    fn ui_theme_defaults_to_duckx_light_desktop() {
        let ui = UiTheme::default();
        assert_eq!(ui.theme, Theme::duckx_light());
        assert_eq!(ui.density, Density::Desktop);
    }

    #[test]
    fn filesystem_assets_discovers_google_sans_fonts() {
        let assets = FilesystemAssets::discover();
        let listed = assets.list(UI_FONT_DIR).expect("list Google Sans assets");
        let expected_faces = [
            "GoogleSans-Regular.ttf",
            "GoogleSans-Medium.ttf",
            "GoogleSans-SemiBold.ttf",
            "GoogleSans-Bold.ttf",
            "GoogleSans-Italic.ttf",
            "GoogleSans-MediumItalic.ttf",
            "GoogleSans-SemiBoldItalic.ttf",
            "GoogleSans-BoldItalic.ttf",
        ];
        for face in expected_faces {
            let full = format!("{UI_FONT_DIR}/{face}");
            assert!(
                listed.iter().any(|p| p.as_ref() == full),
                "missing {full} in {listed:?}"
            );
        }
        assert!(
            listed
                .iter()
                .any(|p| p.as_ref() == format!("{UI_FONT_DIR}/OFL.txt")),
            "missing OFL.txt in {listed:?}"
        );

        let regular = assets
            .load(&format!("{UI_FONT_DIR}/GoogleSans-Regular.ttf"))
            .expect("load GoogleSans-Regular.ttf")
            .expect("GoogleSans-Regular.ttf present");
        assert!(!regular.is_empty());
    }

    #[test]
    fn filesystem_assets_discovers_caskaydia_mono_font() {
        let assets = FilesystemAssets::discover();
        let listed = assets
            .list(MONO_FONT_DIR)
            .expect("list CaskaydiaMono assets");
        let font_path = format!("{MONO_FONT_DIR}/CaskaydiaMonoNerdFontMono-Regular.ttf");
        assert!(
            listed.iter().any(|p| p.as_ref() == font_path),
            "missing {font_path} in {listed:?}"
        );
        assert!(
            listed
                .iter()
                .any(|p| p.as_ref() == format!("{MONO_FONT_DIR}/OFL.txt")),
            "missing OFL.txt in {listed:?}"
        );
        let bytes = assets
            .load(&font_path)
            .expect("load CaskaydiaMonoNerdFontMono-Regular.ttf")
            .expect("CaskaydiaMonoNerdFontMono-Regular.ttf present");
        assert!(!bytes.is_empty());
    }

    #[test]
    fn filesystem_assets_caches_loaded_bytes_in_memory() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_path = std::env::temp_dir().join(format!("duckx_asset_cache_{stamp}.svg"));
        std::fs::write(&temp_path, b"<svg>cached</svg>").expect("write temp svg");

        let assets = FilesystemAssets::discover();
        let path_str = temp_path.to_string_lossy().to_string();
        let first = assets
            .load(&path_str)
            .expect("first load")
            .expect("some bytes");
        assert_eq!(first.as_ref(), b"<svg>cached</svg>");

        std::fs::remove_file(&temp_path).expect("remove temp svg");
        let second = assets
            .load(&path_str)
            .expect("second load hits memory cache")
            .expect("cached bytes survive file removal");
        assert_eq!(second.as_ref(), b"<svg>cached</svg>");
    }
}
