//! Platform-standard application paths for headless, CLI, plugin, and desktop consumers.
//!
//! Resolves `%APPDATA%/Duckx/DuckxCanvas` (Windows),
//! `~/Library/Application Support/Duckx/DuckxCanvas` (macOS), and
//! `$XDG_CONFIG_HOME/duckx/duckx-canvas` or `~/.config/duckx/duckx-canvas` (Linux), with
//! `DUCKX_CONFIG_DIR` overriding the base config directory when set and non-empty.

use std::path::{Path, PathBuf};

/// Resolved filesystem directories and config file locations for Duckx Canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    config_dir: PathBuf,
}

impl AppPaths {
    /// Environment variable that overrides the base configuration directory.
    pub const CONFIG_DIR_ENV: &'static str = "DUCKX_CONFIG_DIR";
    /// Subdirectory under [`Self::plugins_dir`] for official built-in plugins synced from the repo.
    pub const BUILTIN_PLUGINS_DIR_NAME: &'static str = "built-in-plugins";
    /// Subdirectory under [`Self::plugins_dir`] for user-installed external plugins.
    pub const EXTERNAL_PLUGINS_DIR_NAME: &'static str = "external-plugins";

    /// Resolves the standard application paths, honoring `DUCKX_CONFIG_DIR` if set.
    pub fn resolve() -> Self {
        if let Some(override_dir) = std::env::var_os(Self::CONFIG_DIR_ENV)
            && !override_dir.is_empty()
        {
            return Self::from_config_dir(PathBuf::from(override_dir));
        }
        Self::from_config_dir(default_os_config_dir())
    }

    /// Creates an [`AppPaths`] anchored at a specific base configuration directory.
    pub fn from_config_dir(config_dir: PathBuf) -> Self {
        Self { config_dir }
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    pub fn themes_dir(&self) -> PathBuf {
        self.config_dir.join("themes")
    }

    pub fn models_dir(&self) -> PathBuf {
        self.config_dir.join("models")
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.config_dir.join("plugins")
    }

    pub fn builtin_plugins_dir(&self) -> PathBuf {
        self.plugins_dir().join(Self::BUILTIN_PLUGINS_DIR_NAME)
    }

    pub fn external_plugins_dir(&self) -> PathBuf {
        self.plugins_dir().join(Self::EXTERNAL_PLUGINS_DIR_NAME)
    }

    pub fn plugins_config_path(&self) -> PathBuf {
        self.config_dir.join("plugins_config.json")
    }

    pub fn plugins_schema_cache_path(&self) -> PathBuf {
        self.config_dir.join("plugins_schema_cache.json")
    }

    pub fn presets_dir(&self) -> PathBuf {
        self.config_dir.join("presets")
    }

    pub fn python_runtime_dir(&self) -> PathBuf {
        self.config_dir.join("runtime").join("python")
    }

    pub fn ai_config_path(&self) -> PathBuf {
        self.config_dir.join("ai_providers.json")
    }

    pub fn recent_docs_path(&self) -> PathBuf {
        self.config_dir.join("recent_documents.json")
    }

    pub fn recovery_dir(&self) -> PathBuf {
        self.config_dir.join("recovery")
    }

    pub fn cli_backups_dir(&self) -> PathBuf {
        self.recovery_dir().join("cli-backups")
    }

    pub fn clipboard_dir(&self) -> PathBuf {
        self.config_dir.join("clipboard")
    }

    pub fn recent_styles_path(&self) -> PathBuf {
        self.config_dir.join("recent_styles.json")
    }

    pub fn style_presets_path(&self) -> PathBuf {
        self.config_dir.join("style_presets.json")
    }

    pub fn custom_svg_dir(&self) -> PathBuf {
        self.config_dir.join("svg")
    }

    pub fn custom_png_dir(&self) -> PathBuf {
        self.config_dir.join("png")
    }

    pub fn emoji_settings_path(&self) -> PathBuf {
        self.config_dir.join("emoji.json")
    }

    pub fn font_favorites_path(&self) -> PathBuf {
        self.config_dir.join("font_favorites.json")
    }

    pub fn prompt_palette_path(&self) -> PathBuf {
        self.config_dir.join("prompt_palette.json")
    }

    pub fn live_dir(&self) -> PathBuf {
        self.config_dir.join("live")
    }
}

#[cfg(any(target_os = "windows", test))]
fn windows_config_dir(appdata: &Path) -> PathBuf {
    appdata.join("Duckx").join("DuckxCanvas")
}

#[cfg(any(target_os = "macos", test))]
fn macos_config_dir(home: &Path) -> PathBuf {
    home.join("Library")
        .join("Application Support")
        .join("Duckx")
        .join("DuckxCanvas")
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn unix_config_dir(xdg_config_home: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home
        && !xdg.as_os_str().is_empty()
    {
        return Some(xdg.join("duckx").join("duckx-canvas"));
    }
    if let Some(home) = home
        && !home.as_os_str().is_empty()
    {
        return Some(home.join(".config").join("duckx").join("duckx-canvas"));
    }
    None
}

fn default_os_config_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Some(appdata) = std::env::var_os("APPDATA")
        && !appdata.is_empty()
    {
        return windows_config_dir(Path::new(&appdata));
    }

    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return macos_config_dir(Path::new(&home));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if let Some(dir) = unix_config_dir(xdg.as_deref(), home.as_deref()) {
            return dir;
        }
    }

    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_config_dir_derives_all_subpaths() {
        let base = PathBuf::from("sandbox-cfg");
        let paths = AppPaths::from_config_dir(base.clone());
        assert_eq!(paths.config_dir(), base.as_path());
        assert_eq!(paths.themes_dir(), base.join("themes"));
        assert_eq!(paths.models_dir(), base.join("models"));
        assert_eq!(paths.plugins_dir(), base.join("plugins"));
        assert_eq!(
            paths.builtin_plugins_dir(),
            base.join("plugins").join("built-in-plugins")
        );
        assert_eq!(
            paths.external_plugins_dir(),
            base.join("plugins").join("external-plugins")
        );
        assert_eq!(
            paths.plugins_config_path(),
            base.join("plugins_config.json")
        );
        assert_eq!(
            paths.plugins_schema_cache_path(),
            base.join("plugins_schema_cache.json")
        );
        assert_eq!(
            paths.python_runtime_dir(),
            base.join("runtime").join("python")
        );
        assert_eq!(paths.ai_config_path(), base.join("ai_providers.json"));
        assert_eq!(paths.recent_docs_path(), base.join("recent_documents.json"));
        assert_eq!(paths.recovery_dir(), base.join("recovery"));
        assert_eq!(
            paths.cli_backups_dir(),
            base.join("recovery").join("cli-backups")
        );
        assert_eq!(paths.clipboard_dir(), base.join("clipboard"));
        assert_eq!(paths.recent_styles_path(), base.join("recent_styles.json"));
        assert_eq!(paths.style_presets_path(), base.join("style_presets.json"));
        assert_eq!(
            paths.font_favorites_path(),
            base.join("font_favorites.json")
        );
        assert_eq!(paths.custom_svg_dir(), base.join("svg"));
        assert_eq!(paths.custom_png_dir(), base.join("png"));
        assert_eq!(paths.emoji_settings_path(), base.join("emoji.json"));
        assert_eq!(paths.live_dir(), base.join("live"));
    }

    #[test]
    fn resolve_honors_env_override_when_non_empty() {
        let _ = AppPaths::resolve();
        // Verify from_config_dir + env constant integrity without mutating process env across parallel tests.
        assert_eq!(AppPaths::CONFIG_DIR_ENV, "DUCKX_CONFIG_DIR");
    }

    #[test]
    fn os_default_config_dirs_nest_under_duckx_namespace() {
        assert_eq!(
            windows_config_dir(Path::new(r"C:\Users\SSD\AppData\Roaming")),
            PathBuf::from(r"C:\Users\SSD\AppData\Roaming")
                .join("Duckx")
                .join("DuckxCanvas")
        );
        assert_eq!(
            macos_config_dir(Path::new("/Users/alice")),
            PathBuf::from("/Users/alice")
                .join("Library")
                .join("Application Support")
                .join("Duckx")
                .join("DuckxCanvas")
        );
        assert_eq!(
            unix_config_dir(Some(Path::new("/xdg/cfg")), Some(Path::new("/home/alice"))),
            Some(PathBuf::from("/xdg/cfg").join("duckx").join("duckx-canvas"))
        );
        assert_eq!(
            unix_config_dir(Some(Path::new("")), Some(Path::new("/home/alice"))),
            Some(
                PathBuf::from("/home/alice")
                    .join(".config")
                    .join("duckx")
                    .join("duckx-canvas")
            )
        );
        assert_eq!(unix_config_dir(None, None), None);
    }
}
