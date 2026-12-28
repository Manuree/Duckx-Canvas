//! Palette library scanner and per-palette `.json` storage.
//!
//! All palettes live under `<config_dir>/palettes/`. Sub-folders become collapsible
//! collections. Each palette object is stored as its own `.json` file. No recent
//! usage list is persisted.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use duckx_core::data::PaletteSwatchSeed;
use duckx_core::{ColorPalette, Rgba};
use serde::{Deserialize, Serialize};

use crate::custom_svg::{
    CACHE_CHECK_INTERVAL, CUSTOM_SVG_UNCATEGORIZED, asset_root_generation,
    group_name_from_rel_path, sanitize_library_name,
};
use crate::style_store::config_dir;

const PALETTE_SETTINGS_FILE: &str = "palette_library.json";

fn default_palette_version() -> u32 {
    1
}

pub fn custom_palette_dir() -> PathBuf {
    config_dir().join("palettes")
}

pub fn custom_palette_settings_path() -> PathBuf {
    config_dir().join(PALETTE_SETTINGS_FILE)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaletteLibrarySettings {
    #[serde(default)]
    pub collapsed_groups: BTreeSet<String>,
    #[serde(default)]
    pub known_groups: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedPaletteSwatch {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hex: Option<String>,
    #[serde(default)]
    pub color: Option<[f32; 4]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedPaletteFile {
    #[serde(default = "default_palette_version")]
    pub version: u32,
    pub title: String,
    #[serde(default)]
    pub swatches: Vec<SavedPaletteSwatch>,
}

impl SavedPaletteFile {
    pub fn from_palette(pal: &ColorPalette) -> Self {
        Self {
            version: default_palette_version(),
            title: pal.title.to_string(),
            swatches: pal
                .swatches
                .iter()
                .map(|s| SavedPaletteSwatch {
                    name: s.name.to_string(),
                    hex: Some(s.hex_string()),
                    color: Some([s.color.r, s.color.g, s.color.b, s.color.a]),
                })
                .collect(),
        }
    }

    pub fn to_color_palette(&self) -> ColorPalette {
        let seeds: Vec<PaletteSwatchSeed> = self
            .swatches
            .iter()
            .filter_map(|s| {
                let color = s
                    .color
                    .map(|[r, g, b, a]| {
                        Rgba::new(
                            r.clamp(0.0, 1.0),
                            g.clamp(0.0, 1.0),
                            b.clamp(0.0, 1.0),
                            a.clamp(0.0, 1.0),
                        )
                    })
                    .or_else(|| s.hex.as_deref().and_then(parse_hex_rgba))?;
                Some(PaletteSwatchSeed {
                    name: Arc::from(s.name.as_str()),
                    color,
                })
            })
            .collect();
        ColorPalette::from_seeds(self.title.as_str(), seeds)
    }

    pub fn resolved_swatches(&self) -> Vec<(String, Rgba)> {
        self.swatches
            .iter()
            .filter_map(|s| {
                let color = s
                    .color
                    .map(|[r, g, b, a]| {
                        Rgba::new(
                            r.clamp(0.0, 1.0),
                            g.clamp(0.0, 1.0),
                            b.clamp(0.0, 1.0),
                            a.clamp(0.0, 1.0),
                        )
                    })
                    .or_else(|| s.hex.as_deref().and_then(parse_hex_rgba))?;
                Some((s.name.clone(), color))
            })
            .collect()
    }
}

fn parse_hex_rgba(raw: &str) -> Option<Rgba> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Rgba::new(
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
                1.0,
            ))
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some(Rgba::new(
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
                a as f32 / 255.0,
            ))
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaletteLibraryItem {
    pub rel_path: String,
    pub abs_path: PathBuf,
    pub display_name: String,
    pub swatches: Vec<(String, Rgba)>,
    pub mtime_secs: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaletteLibraryGroup {
    pub name: String,
    pub items: Vec<PaletteLibraryItem>,
}

fn load_palette_settings_from(path: &Path) -> PaletteLibrarySettings {
    let Ok(raw) = fs::read_to_string(path) else {
        return PaletteLibrarySettings::default();
    };
    serde_json::from_str::<PaletteLibrarySettings>(&raw).unwrap_or_else(|err| {
        log::warn!("failed to parse {}: {err:#}", path.display());
        PaletteLibrarySettings::default()
    })
}

fn save_palette_settings_to(path: &Path, settings: &PaletteLibrarySettings) {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(err) = fs::create_dir_all(parent)
    {
        log::warn!("failed to create {}: {err:#}", parent.display());
        return;
    }
    match serde_json::to_string_pretty(settings) {
        Ok(json) => {
            if let Err(err) = fs::write(path, json) {
                log::warn!("failed to write {}: {err:#}", path.display());
            }
        }
        Err(err) => log::warn!("failed to serialize palette library settings: {err:#}"),
    }
}

fn system_time_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn strip_json_extension(raw: &str) -> &str {
    let t = raw.trim();
    if t.len() >= 5 && t[t.len() - 5..].eq_ignore_ascii_case(".json") {
        &t[..t.len() - 5]
    } else {
        t
    }
}

fn unique_json_file_path(dir: &Path, stem: &str) -> PathBuf {
    let candidate = dir.join(format!("{stem}.json"));
    if !candidate.exists() {
        return candidate;
    }
    for n in 2..=10_000 {
        let next = dir.join(format!("{stem}-{n}.json"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem}-{}.json", system_time_secs(SystemTime::now())))
}

pub fn scan_palette_groups(root: &Path) -> Vec<PaletteLibraryGroup> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut buckets: BTreeMap<String, Vec<PaletteLibraryItem>> = BTreeMap::new();
    walk_palette_dir(root, root, &mut buckets);

    let mut groups: Vec<PaletteLibraryGroup> = buckets
        .into_iter()
        .map(|(name, mut items)| {
            items.sort_by(|a, b| {
                a.display_name
                    .to_ascii_lowercase()
                    .cmp(&b.display_name.to_ascii_lowercase())
                    .then_with(|| a.rel_path.cmp(&b.rel_path))
            });
            PaletteLibraryGroup { name, items }
        })
        .collect();
    groups.sort_by(|a, b| {
        let a_uncat = a.name == CUSTOM_SVG_UNCATEGORIZED;
        let b_uncat = b.name == CUSTOM_SVG_UNCATEGORIZED;
        a_uncat
            .cmp(&b_uncat)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    groups
}

fn walk_palette_dir(
    root: &Path,
    dir: &Path,
    buckets: &mut BTreeMap<String, Vec<PaletteLibraryItem>>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut has_child_dir = false;
    let mut has_matching_file = false;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if file_name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            has_child_dir = true;
            walk_palette_dir(root, &path, buckets);
            continue;
        }
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if !is_json {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let saved = match serde_json::from_str::<SavedPaletteFile>(&raw) {
            Ok(s) => s,
            Err(err) => {
                log::warn!("skipping malformed palette {}: {err:#}", path.display());
                continue;
            }
        };
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel_path = rel.to_string_lossy().replace('\\', "/");
        if rel_path.is_empty() {
            continue;
        }
        has_matching_file = true;
        let group_name = group_name_from_rel_path(&rel_path);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(file_name);
        let display_name = if saved.title.trim().is_empty() {
            stem.to_string()
        } else {
            saved.title.trim().to_string()
        };
        let mtime_secs = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .map(system_time_secs)
            .unwrap_or(0);
        let swatches = saved.resolved_swatches();
        buckets.entry(group_name).or_default().push(PaletteLibraryItem {
            rel_path,
            abs_path: path,
            display_name,
            swatches,
            mtime_secs,
        });
    }
    if dir != root
        && !has_child_dir
        && !has_matching_file
        && let Ok(rel_dir) = dir.strip_prefix(root)
    {
        let key = rel_dir.to_string_lossy().replace('\\', "/");
        if !key.is_empty() {
            buckets.entry(key).or_default();
        }
    }
}

pub struct PaletteLibrary {
    root: PathBuf,
    settings_path: PathBuf,
    groups: Vec<PaletteLibraryGroup>,
    by_rel: HashMap<String, PaletteLibraryItem>,
    last_check: Option<Instant>,
    root_generation: Option<u64>,
    force_reload: bool,
    pub settings: PaletteLibrarySettings,
}

impl PaletteLibrary {
    pub fn load() -> Self {
        Self::with_paths(custom_palette_dir(), custom_palette_settings_path())
    }

    pub fn with_paths(root: PathBuf, settings_path: PathBuf) -> Self {
        let settings = load_palette_settings_from(&settings_path);
        Self {
            root,
            settings_path,
            groups: Vec::new(),
            by_rel: HashMap::new(),
            last_check: None,
            root_generation: None,
            force_reload: true,
            settings,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn invalidate(&mut self) {
        self.last_check = None;
        self.root_generation = None;
        self.force_reload = true;
    }

    pub fn ensure_refreshed(&mut self) {
        let now = Instant::now();
        let due = self
            .last_check
            .map(|t| now.duration_since(t) >= CACHE_CHECK_INTERVAL)
            .unwrap_or(true);
        if !due && !self.force_reload && self.root_generation.is_some() {
            return;
        }
        self.last_check = Some(now);
        let hash_gen = asset_root_generation(&self.root);
        if !self.force_reload && self.root_generation == Some(hash_gen) {
            return;
        }

        let groups = scan_palette_groups(&self.root);
        let mut by_rel = HashMap::new();
        let mut changed = false;
        for group in &groups {
            if !self.settings.known_groups.contains(&group.name) {
                self.settings.known_groups.insert(group.name.clone());
                changed = true;
            }
            for item in &group.items {
                by_rel.insert(item.rel_path.clone(), item.clone());
            }
        }
        self.groups = groups;
        self.by_rel = by_rel;
        self.root_generation = Some(hash_gen);
        self.force_reload = false;
        if changed {
            save_palette_settings_to(&self.settings_path, &self.settings);
        }
    }

    pub fn groups(&mut self) -> &[PaletteLibraryGroup] {
        self.ensure_refreshed();
        &self.groups
    }

    #[cfg(test)]
    pub fn item(&mut self, rel_path: &str) -> Option<&PaletteLibraryItem> {
        self.ensure_refreshed();
        self.by_rel.get(rel_path)
    }

    pub fn collection_names(&mut self) -> Vec<String> {
        self.ensure_refreshed();
        self.groups.iter().map(|g| g.name.clone()).collect()
    }

    pub fn toggle_group_collapsed(&mut self, group_name: &str) {
        if !self.settings.collapsed_groups.remove(group_name) {
            self.settings
                .collapsed_groups
                .insert(group_name.to_string());
        }
        save_palette_settings_to(&self.settings_path, &self.settings);
    }

    fn collection_dir_for(&self, group_name: &str) -> PathBuf {
        if group_name == CUSTOM_SVG_UNCATEGORIZED {
            self.root.clone()
        } else {
            self.root.join(group_name.replace('/', std::path::MAIN_SEPARATOR_STR))
        }
    }

    pub fn create_collection(&mut self, raw_name: &str) -> Result<String, String> {
        let name = sanitize_library_name(raw_name)?;
        if name == CUSTOM_SVG_UNCATEGORIZED {
            return Err(format!("`{CUSTOM_SVG_UNCATEGORIZED}` is reserved"));
        }
        let dir = self.root.join(&name);
        if dir.exists() {
            return Err(format!("Collection `{name}` already exists"));
        }
        fs::create_dir_all(&dir).map_err(|err| format!("Failed to create folder: {err}"))?;
        self.settings.known_groups.insert(name.clone());
        self.settings.collapsed_groups.remove(&name);
        save_palette_settings_to(&self.settings_path, &self.settings);
        self.invalidate();
        self.ensure_refreshed();
        Ok(name)
    }

    pub fn rename_collection(
        &mut self,
        old_name: &str,
        raw_new_name: &str,
    ) -> Result<String, String> {
        if old_name == CUSTOM_SVG_UNCATEGORIZED {
            return Err(format!("Cannot rename `{CUSTOM_SVG_UNCATEGORIZED}`"));
        }
        let new_name = sanitize_library_name(raw_new_name)?;
        if new_name == CUSTOM_SVG_UNCATEGORIZED {
            return Err(format!("`{CUSTOM_SVG_UNCATEGORIZED}` is reserved"));
        }
        if new_name == old_name {
            return Ok(new_name);
        }
        let old_dir = self.collection_dir_for(old_name);
        if !old_dir.is_dir() {
            return Err(format!("Collection `{old_name}` not found"));
        }
        let new_dir = self.root.join(&new_name);
        if new_dir.exists() {
            return Err(format!("Collection `{new_name}` already exists"));
        }
        fs::rename(&old_dir, &new_dir)
            .map_err(|err| format!("Failed to rename collection: {err}"))?;
        let was_collapsed = self.settings.collapsed_groups.remove(old_name);
        self.settings.known_groups.remove(old_name);
        self.settings.known_groups.insert(new_name.clone());
        if was_collapsed {
            self.settings.collapsed_groups.insert(new_name.clone());
        }
        save_palette_settings_to(&self.settings_path, &self.settings);
        self.invalidate();
        self.ensure_refreshed();
        Ok(new_name)
    }

    pub fn delete_collection(&mut self, group_name: &str) -> Result<usize, String> {
        if group_name == CUSTOM_SVG_UNCATEGORIZED {
            return Err(format!("Cannot delete `{CUSTOM_SVG_UNCATEGORIZED}`"));
        }
        let dir = self.collection_dir_for(group_name);
        if !dir.is_dir() {
            return Err(format!("Collection `{group_name}` not found"));
        }
        let count = self
            .groups
            .iter()
            .find(|g| g.name == group_name)
            .map(|g| g.items.len())
            .unwrap_or(0);
        fs::remove_dir_all(&dir).map_err(|err| format!("Failed to delete collection: {err}"))?;
        self.settings.collapsed_groups.remove(group_name);
        self.settings.known_groups.remove(group_name);
        save_palette_settings_to(&self.settings_path, &self.settings);
        self.invalidate();
        self.ensure_refreshed();
        Ok(count)
    }

    pub fn save_palette_to_collection(
        &mut self,
        group_name: &str,
        raw_name: &str,
        palette: &ColorPalette,
    ) -> Result<PaletteLibraryItem, String> {
        let stem = sanitize_library_name(strip_json_extension(raw_name))?;
        let dir = self.collection_dir_for(group_name);
        fs::create_dir_all(&dir).map_err(|err| format!("Failed to create folder: {err}"))?;
        let target_path = unique_json_file_path(&dir, &stem);
        let mut saved = SavedPaletteFile::from_palette(palette);
        saved.title = stem.clone();
        let json = serde_json::to_string_pretty(&saved)
            .map_err(|err| format!("Failed to serialize palette: {err}"))?;
        fs::write(&target_path, json)
            .map_err(|err| format!("Failed to write palette file: {err}"))?;
        let rel_path = target_path
            .strip_prefix(&self.root)
            .map_err(|err| format!("Invalid palette path: {err}"))?
            .to_string_lossy()
            .replace('\\', "/");
        self.invalidate();
        self.ensure_refreshed();
        self.by_rel
            .get(&rel_path)
            .cloned()
            .ok_or_else(|| "Saved palette could not be indexed".to_string())
    }

    pub fn import_json_file_to_collection(
        &mut self,
        group_name: &str,
        src_path: &Path,
    ) -> Result<PaletteLibraryItem, String> {
        let raw = fs::read_to_string(src_path)
            .map_err(|err| format!("Failed to read palette file: {err}"))?;
        let saved: SavedPaletteFile = serde_json::from_str(&raw)
            .map_err(|err| format!("Invalid palette JSON: {err}"))?;
        let fallback_stem = src_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Palette");
        let name = if saved.title.trim().is_empty() {
            fallback_stem
        } else {
            saved.title.trim()
        };
        let pal = saved.to_color_palette();
        self.save_palette_to_collection(group_name, name, &pal)
    }

    pub fn rename_item(
        &mut self,
        rel_path: &str,
        raw_new_name: &str,
    ) -> Result<PaletteLibraryItem, String> {
        let new_stem = sanitize_library_name(strip_json_extension(raw_new_name))?;
        self.ensure_refreshed();
        let Some(existing) = self.by_rel.get(rel_path).cloned() else {
            return Err("Palette not found".to_string());
        };
        let parent = existing
            .abs_path
            .parent()
            .ok_or_else(|| "Invalid palette path".to_string())?;
        let raw = fs::read_to_string(&existing.abs_path)
            .map_err(|err| format!("Failed to read palette: {err}"))?;
        let mut saved: SavedPaletteFile = serde_json::from_str(&raw)
            .map_err(|err| format!("Invalid palette JSON: {err}"))?;
        saved.title = new_stem.clone();
        let current_stem = existing
            .abs_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let target_path = if current_stem == new_stem {
            existing.abs_path.clone()
        } else {
            let next = unique_json_file_path(parent, &new_stem);
            fs::rename(&existing.abs_path, &next)
                .map_err(|err| format!("Failed to rename file: {err}"))?;
            next
        };
        let json = serde_json::to_string_pretty(&saved)
            .map_err(|err| format!("Failed to serialize palette: {err}"))?;
        fs::write(&target_path, json).map_err(|err| format!("Failed to write palette: {err}"))?;
        let new_rel = target_path
            .strip_prefix(&self.root)
            .map_err(|err| format!("Invalid palette path: {err}"))?
            .to_string_lossy()
            .replace('\\', "/");
        self.invalidate();
        self.ensure_refreshed();
        self.by_rel
            .get(&new_rel)
            .cloned()
            .ok_or_else(|| "Renamed palette could not be indexed".to_string())
    }

    pub fn move_item_to_collection(
        &mut self,
        rel_path: &str,
        target_group: &str,
    ) -> Result<PaletteLibraryItem, String> {
        self.ensure_refreshed();
        let Some(existing) = self.by_rel.get(rel_path).cloned() else {
            return Err("Palette not found".to_string());
        };
        let current_group = group_name_from_rel_path(rel_path);
        if current_group == target_group {
            return Ok(existing);
        }
        let target_dir = self.collection_dir_for(target_group);
        fs::create_dir_all(&target_dir)
            .map_err(|err| format!("Failed to create target folder: {err}"))?;
        let stem = existing
            .abs_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Palette");
        let target_path = unique_json_file_path(&target_dir, stem);
        fs::rename(&existing.abs_path, &target_path)
            .map_err(|err| format!("Failed to move palette: {err}"))?;
        let new_rel = target_path
            .strip_prefix(&self.root)
            .map_err(|err| format!("Invalid palette path: {err}"))?
            .to_string_lossy()
            .replace('\\', "/");
        self.invalidate();
        self.ensure_refreshed();
        self.by_rel
            .get(&new_rel)
            .cloned()
            .ok_or_else(|| "Moved palette could not be indexed".to_string())
    }

    pub fn delete_item(&mut self, rel_path: &str) -> Result<(), String> {
        self.ensure_refreshed();
        let Some(existing) = self.by_rel.get(rel_path).cloned() else {
            return Err("Palette not found".to_string());
        };
        fs::remove_file(&existing.abs_path)
            .map_err(|err| format!("Failed to delete palette: {err}"))?;
        self.invalidate();
        self.ensure_refreshed();
        Ok(())
    }

    pub fn load_palette_object(&mut self, rel_path: &str) -> Result<ColorPalette, String> {
        self.ensure_refreshed();
        let Some(existing) = self.by_rel.get(rel_path).cloned() else {
            return Err("Palette not found".to_string());
        };
        let raw = fs::read_to_string(&existing.abs_path)
            .map_err(|err| format!("Failed to read palette: {err}"))?;
        let saved: SavedPaletteFile = serde_json::from_str(&raw)
            .map_err(|err| format!("Invalid palette JSON: {err}"))?;
        Ok(saved.to_color_palette())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duckx-palette-lib-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn palette_library_crud_and_json_roundtrip() {
        let base = temp_dir("crud");
        let root = base.join("palettes");
        let settings = base.join("palette_library.json");
        let mut lib = PaletteLibrary::with_paths(root.clone(), settings);

        let col = lib.create_collection("Brand").expect("create collection");
        assert_eq!(col, "Brand");
        assert_eq!(lib.collection_names(), vec!["Brand".to_string()]);

        let mut pal = ColorPalette::new();
        pal.set_title("Primary Brand");
        let saved = lib
            .save_palette_to_collection("Brand", "Primary Brand", &pal)
            .expect("save palette");
        assert!(saved.abs_path.extension().is_some_and(|e| e == "json"));
        assert_eq!(saved.swatches.len(), 5);
        assert_eq!(saved.display_name, "Primary Brand");

        let loaded = lib
            .load_palette_object(&saved.rel_path)
            .expect("load palette object");
        assert_eq!(loaded.title.as_ref(), "Primary Brand");
        assert_eq!(loaded.swatches.len(), 5);
        assert_eq!(loaded.swatches[0].hex_string(), "#CBA6F7");

        let renamed = lib
            .rename_item(&saved.rel_path, "Core Brand")
            .expect("rename item");
        assert_eq!(renamed.display_name, "Core Brand");

        let _ = lib.create_collection("UI").expect("create UI");
        let moved = lib
            .move_item_to_collection(&renamed.rel_path, "UI")
            .expect("move item");
        assert!(moved.rel_path.starts_with("UI/"));

        lib.delete_item(&moved.rel_path).expect("delete item");
        assert!(lib.item(&moved.rel_path).is_none());

        let _ = fs::remove_dir_all(&base);
    }
}
