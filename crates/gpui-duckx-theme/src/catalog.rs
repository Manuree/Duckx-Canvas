//! Theme catalog & directory discovery (ROADMAP Phase 1.1).
//!
//! Separates built-in (read-only) presets from editable user theme JSON files.
//! Built-ins are every `assets/themes/*.json` file. User themes live in the
//! user themes folder, with duplicate, rename, delete, import, save, and reload.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};

use crate::io::{LoadWarning, load_theme_file, parse_theme, save_theme_file};
use crate::presets::{embedded_source, load_builtin_themes};
use crate::tokens::{Appearance, Theme, ThemeSwatches};

/// Origin of a [`ThemeEntry`] in a [`ThemeCatalog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThemeSource {
    /// Read-only preset loaded from `assets/themes/*.json` (embedded fallback).
    Builtin,
    /// User-editable JSON file inside the discovered user themes folder.
    User,
}

impl ThemeSource {
    pub fn is_builtin(self) -> bool {
        self == ThemeSource::Builtin
    }

    pub fn is_user(self) -> bool {
        self == ThemeSource::User
    }

    pub fn is_read_only(self) -> bool {
        self == ThemeSource::Builtin
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeSource::Builtin => "Built-in",
            ThemeSource::User => "User",
        }
    }
}

/// One discovered theme entry (either built-in or user-owned).
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeEntry {
    pub id: String,
    pub name: String,
    pub appearance: Appearance,
    pub source: ThemeSource,
    pub path: Option<PathBuf>,
    pub theme: Theme,
    pub warnings: Vec<LoadWarning>,
}

impl ThemeEntry {
    pub fn is_read_only(&self) -> bool {
        self.source.is_read_only()
    }

    pub fn swatches(&self) -> ThemeSwatches {
        self.theme.swatches()
    }

    pub fn file_name(&self) -> Option<&str> {
        self.path.as_deref()?.file_name()?.to_str()
    }
}

/// Non-fatal problem encountered while scanning the user themes directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogIssue {
    pub path: PathBuf,
    pub reason: String,
}

impl fmt::Display for CatalogIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.reason)
    }
}

/// Converts a display name into a safe lowercase ASCII filename stem (`<slug>.json`).
///
/// Non-ASCII characters (including Thai) are omitted from the slug while the
/// full UTF-8 display name is preserved in `theme.name` inside the JSON file.
pub fn slugify_theme_name(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug = "custom-theme".to_string();
    }
    if is_windows_reserved_stem(&slug) {
        format!("theme-{slug}")
    } else {
        slug
    }
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

fn builtin_id(stem: &str) -> String {
    format!("builtin:{stem}")
}

fn user_id_for_path(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("custom-theme");
    format!("user:{stem}")
}

fn same_file_name(a: &Path, b: &Path) -> bool {
    match (
        a.file_name().and_then(|s| s.to_str()),
        b.file_name().and_then(|s| s.to_str()),
    ) {
        (Some(na), Some(nb)) => {
            if cfg!(windows) {
                na.eq_ignore_ascii_case(nb)
            } else {
                na == nb
            }
        }
        _ => a == b,
    }
}

fn same_directory(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

fn load_builtin_entries() -> (Vec<ThemeEntry>, Vec<CatalogIssue>) {
    let (loaded, issues) = load_builtin_themes();
    let issues = issues
        .into_iter()
        .map(|issue| CatalogIssue {
            path: issue.path,
            reason: issue.reason,
        })
        .collect();
    let entries = loaded
        .into_iter()
        .map(|item| ThemeEntry {
            id: builtin_id(&item.stem),
            name: item.theme.name.clone(),
            appearance: item.theme.appearance,
            source: ThemeSource::Builtin,
            path: item.path,
            theme: item.theme,
            warnings: item.warnings,
        })
        .collect();
    (entries, issues)
}

/// Manages built-in read-only presets alongside discovered user theme files.
#[derive(Clone, Debug)]
pub struct ThemeCatalog {
    user_dir: Option<PathBuf>,
    entries: Vec<ThemeEntry>,
}

#[cfg(any(target_os = "windows", test))]
fn windows_user_themes_dir(appdata: &Path) -> PathBuf {
    appdata.join("Duckx").join("DuckxCanvas").join("themes")
}

#[cfg(any(target_os = "macos", test))]
fn macos_user_themes_dir(home: &Path) -> PathBuf {
    home.join("Library")
        .join("Application Support")
        .join("Duckx")
        .join("DuckxCanvas")
        .join("themes")
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn unix_user_themes_dir(xdg_config_home: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home
        && !xdg.as_os_str().is_empty()
    {
        return Some(xdg.join("duckx").join("duckx-canvas").join("themes"));
    }
    if let Some(home) = home
        && !home.as_os_str().is_empty()
    {
        return Some(
            home.join(".config")
                .join("duckx")
                .join("duckx-canvas")
                .join("themes"),
        );
    }
    None
}

impl ThemeCatalog {
    /// Creates a catalog containing only the embedded read-only presets.
    pub fn builtins_only() -> Self {
        Self {
            user_dir: None,
            entries: load_builtin_entries().0,
        }
    }

    /// Discovers built-in presets and user themes in `user_dir`.
    ///
    /// Invalid or non-theme JSON files are silently skipped; use
    /// [`ThemeCatalog::discover_with_issues`] to inspect load errors.
    pub fn discover(user_dir: impl Into<PathBuf>) -> Self {
        Self::discover_with_issues(user_dir).0
    }

    /// Discovers built-in presets and user themes in `user_dir`, returning any
    /// per-file read/parse issues without failing discovery.
    pub fn discover_with_issues(user_dir: impl Into<PathBuf>) -> (Self, Vec<CatalogIssue>) {
        let mut catalog = Self {
            user_dir: Some(user_dir.into()),
            entries: Vec::new(),
        };
        let issues = catalog.reload();
        (catalog, issues)
    }

    /// Platform default folder for user themes (used when no app-configured dir is set).
    pub fn default_user_themes_dir() -> PathBuf {
        #[cfg(target_os = "windows")]
        if let Some(appdata) = std::env::var_os("APPDATA")
            && !appdata.is_empty()
        {
            return windows_user_themes_dir(Path::new(&appdata));
        }
        #[cfg(target_os = "macos")]
        if let Some(home) = std::env::var_os("HOME")
            && !home.is_empty()
        {
            return macos_user_themes_dir(Path::new(&home));
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
            let home = std::env::var_os("HOME").map(PathBuf::from);
            if let Some(dir) = unix_user_themes_dir(xdg.as_deref(), home.as_deref()) {
                return dir;
            }
        }
        PathBuf::from("user-themes")
    }

    pub fn user_dir(&self) -> Option<&Path> {
        self.user_dir.as_deref()
    }

    pub fn entries(&self) -> &[ThemeEntry] {
        &self.entries
    }

    pub fn builtins(&self) -> impl Iterator<Item = &ThemeEntry> {
        self.entries.iter().filter(|e| e.source.is_builtin())
    }

    pub fn user_themes(&self) -> impl Iterator<Item = &ThemeEntry> {
        self.entries.iter().filter(|e| e.source.is_user())
    }

    pub fn get(&self, id: &str) -> Option<&ThemeEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn find_by_name(&self, name: &str) -> Option<&ThemeEntry> {
        self.entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }

    pub fn find_by_path(&self, path: &Path) -> Option<&ThemeEntry> {
        let canon = std::fs::canonicalize(path).ok();
        self.entries.iter().find(|e| {
            let Some(ep) = e.path.as_deref() else {
                return false;
            };
            if ep == path {
                return true;
            }
            if let (Some(ca), Ok(cb)) = (&canon, std::fs::canonicalize(ep)) {
                ca == &cb
            } else {
                false
            }
        })
    }

    /// Re-scans built-in presets and `user_dir`, keeping built-ins first and
    /// sorting user themes case-insensitively by name.
    pub fn reload(&mut self) -> Vec<CatalogIssue> {
        let (mut entries, mut issues) = load_builtin_entries();
        let mut user_entries = Vec::new();

        if let Some(dir) = &self.user_dir
            && let Ok(read_dir) = std::fs::read_dir(dir)
        {
            for item in read_dir.flatten() {
                let path = item.path();
                if !path.is_file() {
                    continue;
                }
                let is_json = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"));
                if !is_json {
                    continue;
                }
                match load_theme_file(&path) {
                    Ok(load) => {
                        user_entries.push(ThemeEntry {
                            id: user_id_for_path(&path),
                            name: load.theme.name.clone(),
                            appearance: load.theme.appearance,
                            source: ThemeSource::User,
                            path: Some(path),
                            theme: load.theme,
                            warnings: load.warnings,
                        });
                    }
                    Err(err) => {
                        issues.push(CatalogIssue {
                            path,
                            reason: format!("{err:#}"),
                        });
                    }
                }
            }
        }

        entries.extend(user_entries);
        self.entries = entries;
        self.sort_entries();
        issues
    }

    /// Duplicates an existing catalog theme (built-in or user) into `user_dir`.
    pub fn duplicate(&mut self, source_id: &str, new_name: Option<&str>) -> Result<ThemeEntry> {
        let source = self
            .get(source_id)
            .with_context(|| format!("unknown theme `{source_id}`"))?
            .theme
            .clone();
        self.duplicate_theme(&source, new_name)
    }

    /// Saves an arbitrary or live-edited [`Theme`] snapshot as a new editable user
    /// theme in `user_dir`.
    pub fn duplicate_theme(&mut self, theme: &Theme, new_name: Option<&str>) -> Result<ThemeEntry> {
        let dir = self.require_user_dir()?.to_path_buf();
        let display_name = match new_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(explicit) => explicit.to_string(),
            None => self.next_copy_name(&theme.name),
        };

        let mut cloned = theme.clone();
        cloned.name = display_name.clone();

        let path = self.unique_user_path(&dir, &display_name, None);
        save_theme_file(&cloned, &path)?;

        let entry = ThemeEntry {
            id: user_id_for_path(&path),
            name: display_name,
            appearance: cloned.appearance,
            source: ThemeSource::User,
            path: Some(path),
            theme: cloned,
            warnings: Vec::new(),
        };
        self.entries.push(entry.clone());
        self.sort_entries();
        Ok(entry)
    }

    /// Writes updated tokens for an existing editable user theme to its JSON file.
    /// Rejects read-only built-in presets.
    pub fn save(&mut self, id: &str, mut theme: Theme) -> Result<ThemeEntry> {
        let idx = self.require_user_entry_index(id)?;
        let path = self.entries[idx]
            .path
            .clone()
            .context("user theme entry is missing a backing path")?;

        if theme.name.trim().is_empty() {
            theme.name = self.entries[idx].name.clone();
        }
        save_theme_file(&theme, &path)?;

        let updated = {
            let entry = &mut self.entries[idx];
            entry.name = theme.name.clone();
            entry.appearance = theme.appearance;
            entry.theme = theme;
            entry.warnings.clear();
            entry.clone()
        };
        self.sort_entries();
        Ok(updated)
    }

    /// Renames an editable user theme in both its JSON (`theme.name`) and on-disk
    /// filename (`<slug>.json`), returning the updated entry (with updated `id`).
    pub fn rename(&mut self, id: &str, new_name: &str) -> Result<ThemeEntry> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            bail!("theme name cannot be empty");
        }
        let dir = self.require_user_dir()?.to_path_buf();
        let idx = self.require_user_entry_index(id)?;
        let old_path = self.entries[idx]
            .path
            .clone()
            .context("user theme entry is missing a backing path")?;

        let mut theme = self.entries[idx].theme.clone();
        theme.name = trimmed.to_string();

        let desired_stem = slugify_theme_name(trimmed);
        let desired_path = dir.join(format!("{desired_stem}.json"));

        let final_path = if same_file_name(&old_path, &desired_path) {
            save_theme_file(&theme, &old_path)?;
            old_path
        } else {
            let target_path = self.unique_user_path(&dir, trimmed, Some(&old_path));
            save_theme_file(&theme, &target_path)?;
            if let Err(err) = std::fs::remove_file(&old_path)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                return Err(err)
                    .with_context(|| format!("removing old theme file {}", old_path.display()));
            }
            target_path
        };

        let new_id = user_id_for_path(&final_path);
        let updated = {
            let entry = &mut self.entries[idx];
            entry.id = new_id;
            entry.name = trimmed.to_string();
            entry.appearance = theme.appearance;
            entry.path = Some(final_path);
            entry.theme = theme;
            entry.warnings.clear();
            entry.clone()
        };
        self.sort_entries();
        Ok(updated)
    }

    /// Deletes an editable user theme JSON file from disk and removes it from the catalog.
    /// Rejects read-only built-in presets.
    pub fn delete(&mut self, id: &str) -> Result<ThemeEntry> {
        let idx = self.require_user_entry_index(id)?;
        let path = self.entries[idx]
            .path
            .clone()
            .context("user theme entry is missing a backing path")?;

        if let Err(err) = std::fs::remove_file(&path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(err).with_context(|| format!("deleting theme file {}", path.display()));
        }

        Ok(self.entries.remove(idx))
    }

    /// Imports an external JSON theme file into `user_dir` (or selects it if it already
    /// resides inside `user_dir`), returning the corresponding [`ThemeEntry`].
    pub fn import_file(&mut self, src_path: impl AsRef<Path>) -> Result<ThemeEntry> {
        let src = src_path.as_ref();
        let dir = self.require_user_dir()?.to_path_buf();
        let load = load_theme_file(src)?;

        if let Some(parent) = src.parent()
            && same_directory(parent, &dir)
        {
            self.reload();
            if let Some(existing) = self.find_by_path(src) {
                return Ok(existing.clone());
            }
        }

        let target_path = self.unique_user_path(&dir, &load.theme.name, None);
        save_theme_file(&load.theme, &target_path)?;

        let entry = ThemeEntry {
            id: user_id_for_path(&target_path),
            name: load.theme.name.clone(),
            appearance: load.theme.appearance,
            source: ThemeSource::User,
            path: Some(target_path),
            theme: load.theme,
            warnings: load.warnings,
        };
        self.entries.push(entry.clone());
        self.sort_entries();
        Ok(entry)
    }

    /// Reloads a single theme entry from its embedded preset or disk JSON file.
    pub fn reload_entry(&mut self, id: &str) -> Result<ThemeEntry> {
        let idx = self
            .entries
            .iter()
            .position(|e| e.id == id)
            .with_context(|| format!("unknown theme `{id}`"))?;

        if self.entries[idx].source.is_builtin() {
            let stem = id.strip_prefix("builtin:").unwrap_or(id).to_string();
            let path = self.entries[idx].path.clone();
            let load = if let Some(path) = path.as_ref() {
                load_theme_file(path)?
            } else {
                let src = embedded_source(&stem)
                    .with_context(|| format!("built-in preset `{id}` not found"))?;
                parse_theme(src)?
            };
            let entry = &mut self.entries[idx];
            entry.name = load.theme.name.clone();
            entry.appearance = load.theme.appearance;
            entry.theme = load.theme;
            entry.warnings = load.warnings;
            return Ok(entry.clone());
        }

        let path = self.entries[idx]
            .path
            .clone()
            .context("user theme entry is missing a backing path")?;
        let load = load_theme_file(&path)?;
        let updated = {
            let entry = &mut self.entries[idx];
            entry.name = load.theme.name.clone();
            entry.appearance = load.theme.appearance;
            entry.theme = load.theme;
            entry.warnings = load.warnings;
            entry.clone()
        };
        self.sort_entries();
        Ok(updated)
    }

    fn require_user_dir(&self) -> Result<&Path> {
        self.user_dir
            .as_deref()
            .context("catalog is read-only (no user themes directory configured)")
    }

    fn require_user_entry_index(&self, id: &str) -> Result<usize> {
        let idx = self
            .entries
            .iter()
            .position(|e| e.id == id)
            .with_context(|| format!("unknown theme `{id}`"))?;
        if self.entries[idx].is_read_only() {
            bail!(
                "built-in theme `{}` is read-only; duplicate it first to customize",
                self.entries[idx].name
            );
        }
        Ok(idx)
    }

    fn next_copy_name(&self, base_name: &str) -> String {
        let trimmed = base_name.trim();
        let root = if trimmed.is_empty() {
            "Custom Theme"
        } else {
            trimmed
        };
        let existing: HashSet<String> = self
            .entries
            .iter()
            .map(|e| e.name.to_ascii_lowercase())
            .collect();

        let first = format!("{root} Copy");
        if !existing.contains(&first.to_ascii_lowercase()) {
            return first;
        }
        for n in 2..10_000 {
            let candidate = format!("{root} Copy {n}");
            if !existing.contains(&candidate.to_ascii_lowercase()) {
                return candidate;
            }
        }
        format!("{root} Copy")
    }

    fn unique_user_path(&self, dir: &Path, name: &str, ignore_path: Option<&Path>) -> PathBuf {
        let base_slug = slugify_theme_name(name);
        let taken = |candidate: &Path| {
            if ignore_path.is_some_and(|p| p == candidate) {
                return false;
            }
            if candidate.exists() {
                return true;
            }
            self.entries.iter().any(|e| {
                e.path
                    .as_deref()
                    .is_some_and(|ep| same_file_name(ep, candidate))
            })
        };

        let first = dir.join(format!("{base_slug}.json"));
        if !taken(&first) {
            return first;
        }
        for n in 2..10_000 {
            let candidate = dir.join(format!("{base_slug}-{n}.json"));
            if !taken(&candidate) {
                return candidate;
            }
        }
        first
    }

    fn sort_entries(&mut self) {
        let mut builtins = Vec::new();
        let mut users = Vec::new();
        for entry in self.entries.drain(..) {
            if entry.source.is_builtin() {
                builtins.push(entry);
            } else {
                users.push(entry);
            }
        }
        users.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.file_name().cmp(&b.file_name()))
        });
        self.entries = builtins;
        self.entries.extend(users);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::color::Color;
    use crate::frame::FrameRuleInputs;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(1);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "gpui_duckx_catalog_test_{label}_{}_{}",
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn slugify_handles_unicode_and_reserved_names() {
        assert_eq!(slugify_theme_name("Duckx Dark"), "duckx-dark");
        assert_eq!(slugify_theme_name("  My   Neon / v2! "), "my-neon-v2");
        assert_eq!(slugify_theme_name("ธีมสีส้ม"), "custom-theme");
        assert_eq!(slugify_theme_name("CON"), "theme-con");
        assert_eq!(slugify_theme_name("lpt1"), "theme-lpt1");
    }

    #[test]
    fn discovery_separates_builtins_and_reports_invalid_files() {
        let dir = TempDirGuard::new("discover");
        std::fs::write(dir.path().join("broken.json"), "{ not json").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "ignored").unwrap();

        let mut custom = Theme::duckx_light();
        custom.name = "Alpha User".into();
        save_theme_file(&custom, dir.path().join("alpha.json")).unwrap();

        let (catalog, issues) = ThemeCatalog::discover_with_issues(dir.path());
        assert_eq!(issues.len(), 1);
        assert!(issues[0].path.ends_with("broken.json"));
        assert!(catalog.builtins().count() >= crate::presets::BUILTIN_SOURCES.len());
        assert!(catalog.get("builtin:duckx-light").unwrap().path.is_some());
        assert_eq!(catalog.user_themes().count(), 1);
        let user = catalog.user_themes().next().unwrap();
        assert_eq!(user.id, "user:alpha");
        assert_eq!(user.name, "Alpha User");
        assert!(!user.is_read_only());
        assert!(catalog.builtins().all(ThemeEntry::is_read_only));
    }

    #[test]
    fn duplicate_save_and_round_trip_preserve_all_phase11_tokens() {
        let dir = TempDirGuard::new("dup_save");
        let mut catalog = ThemeCatalog::discover(dir.path());

        let copy1 = catalog.duplicate("builtin:duckx-dark", None).unwrap();
        assert_eq!(copy1.name, "Duckx Dark Copy");
        assert!(!copy1.is_read_only());
        assert!(copy1.path.as_ref().unwrap().is_file());

        let copy2 = catalog.duplicate("builtin:duckx-dark", None).unwrap();
        assert_eq!(copy2.name, "Duckx Dark Copy 2");
        assert_ne!(copy1.path, copy2.path);

        // Built-ins reject direct save/rename/delete.
        assert!(
            catalog
                .save("builtin:duckx-dark", Theme::duckx_dark())
                .is_err()
        );
        assert!(catalog.rename("builtin:duckx-dark", "Nope").is_err());
        assert!(catalog.delete("builtin:duckx-dark").is_err());

        // Edit copy1 tokens including opacity, blur, shadow, and global Frame rules.
        let mut edited = copy1.theme.clone();
        edited.set_accent(Color::hex(0x56cfe1));
        edited.panel.opacity = 0.82;
        edited.panel.blur = 24.0;
        edited.panel_shadow_opacity = 0.42;
        edited.set_frame_rules(FrameRuleInputs {
            small_radius: 8.0,
            medium_padding: 6.0,
            large_padding: 12.0,
            radius_min: 3.0,
        });

        let saved = catalog.save(&copy1.id, edited.clone()).unwrap();
        assert_eq!(saved.theme, edited);

        // Re-discover from disk and confirm lossless reload.
        let reloaded = ThemeCatalog::discover(dir.path());
        let fetched = reloaded.get(&copy1.id).unwrap();
        assert_eq!(fetched.theme, edited);
        assert!(fetched.theme.frame.is_valid());
    }

    #[test]
    fn rename_handles_new_slug_and_same_slug_case_change() {
        let dir = TempDirGuard::new("rename");
        let mut catalog = ThemeCatalog::discover(dir.path());
        let entry = catalog
            .duplicate("builtin:catppuccin-mocha", Some("ocean breeze"))
            .unwrap();
        let initial_path = entry.path.clone().unwrap();
        assert!(initial_path.ends_with("ocean-breeze.json"));

        // Blank name rejected.
        assert!(catalog.rename(&entry.id, "   ").is_err());

        // Case-only rename keeps the same filename on disk without deleting itself!
        let case_renamed = catalog.rename(&entry.id, "Ocean Breeze").unwrap();
        assert_eq!(case_renamed.name, "Ocean Breeze");
        let case_path = case_renamed.path.clone().unwrap();
        assert!(case_path.is_file());

        // Full rename moves the file and updates ID.
        let moved = catalog.rename(&case_renamed.id, "Sunset Glow").unwrap();
        assert_eq!(moved.name, "Sunset Glow");
        assert_eq!(moved.id, "user:sunset-glow");
        assert!(!case_path.exists());
        assert!(moved.path.as_ref().unwrap().is_file());

        let reloaded = ThemeCatalog::discover(dir.path());
        assert!(reloaded.get("user:sunset-glow").is_some());
        assert_eq!(
            reloaded.get("user:sunset-glow").unwrap().name,
            "Sunset Glow"
        );
    }

    #[test]
    fn delete_import_and_reload_entry_work() {
        let user_dir = TempDirGuard::new("user_ops");
        let ext_dir = TempDirGuard::new("ext_import");

        let mut ext_theme = Theme::duckx_light();
        ext_theme.name = "External Peach".into();
        ext_theme.set_accent(Color::hex(0xff7f6e));
        let ext_path = ext_dir.path().join("external-peach.json");
        save_theme_file(&ext_theme, &ext_path).unwrap();

        let mut catalog = ThemeCatalog::discover(user_dir.path());
        let imported = catalog.import_file(&ext_path).unwrap();
        assert_eq!(imported.name, "External Peach");
        assert!(imported.path.as_ref().unwrap().starts_with(user_dir.path()));

        // Modify file externally, then reload_entry picks up disk change.
        let mut disk_updated = ext_theme.clone();
        disk_updated.panel.blur = 32.0;
        save_theme_file(&disk_updated, imported.path.as_ref().unwrap()).unwrap();
        let reloaded = catalog.reload_entry(&imported.id).unwrap();
        assert_eq!(reloaded.theme.panel.blur, 32.0);

        // Delete removes file and catalog entry.
        let removed_path = imported.path.clone().unwrap();
        catalog.delete(&imported.id).unwrap();
        assert!(!removed_path.exists());
        assert!(catalog.get(&imported.id).is_none());
    }

    #[test]
    fn default_user_themes_dirs_nest_under_duckx_namespace() {
        assert_eq!(
            windows_user_themes_dir(Path::new(r"C:\Users\SSD\AppData\Roaming")),
            PathBuf::from(r"C:\Users\SSD\AppData\Roaming")
                .join("Duckx")
                .join("DuckxCanvas")
                .join("themes")
        );
        assert_eq!(
            macos_user_themes_dir(Path::new("/Users/alice")),
            PathBuf::from("/Users/alice")
                .join("Library")
                .join("Application Support")
                .join("Duckx")
                .join("DuckxCanvas")
                .join("themes")
        );
        assert_eq!(
            unix_user_themes_dir(Some(Path::new("/xdg/cfg")), Some(Path::new("/home/alice"))),
            Some(
                PathBuf::from("/xdg/cfg")
                    .join("duckx")
                    .join("duckx-canvas")
                    .join("themes")
            )
        );
        assert_eq!(
            unix_user_themes_dir(Some(Path::new("")), Some(Path::new("/home/alice"))),
            Some(
                PathBuf::from("/home/alice")
                    .join(".config")
                    .join("duckx")
                    .join("duckx-canvas")
                    .join("themes")
            )
        );
        assert_eq!(unix_user_themes_dir(None, None), None);
    }
}
