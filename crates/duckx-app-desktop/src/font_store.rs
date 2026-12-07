//! Per-user persistent font favorites stored in `font_favorites.json`.

use std::fs;
use std::path::Path;

use duckx_core::AppPaths;

pub fn font_favorites_path() -> std::path::PathBuf {
    AppPaths::resolve().font_favorites_path()
}

pub fn load_font_favorites() -> Vec<String> {
    load_font_favorites_at(&font_favorites_path())
}

pub fn save_font_favorites(favorites: &[String]) {
    save_font_favorites_at(&font_favorites_path(), favorites);
}

pub fn load_font_favorites_at(path: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<String>>(&raw) {
        Ok(list) => normalize_favorites(list),
        Err(err) => {
            log::warn!("failed to parse {}: {err:#}", path.display());
            Vec::new()
        }
    }
}

pub fn save_font_favorites_at(path: &Path, favorites: &[String]) {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(err) = fs::create_dir_all(parent)
    {
        log::warn!("failed to create {}: {err:#}", parent.display());
        return;
    }
    let normalized = normalize_favorites(favorites.to_vec());
    match serde_json::to_string_pretty(&normalized) {
        Ok(json) => {
            if let Err(err) = fs::write(path, json) {
                log::warn!("failed to write {}: {err:#}", path.display());
            }
        }
        Err(err) => log::warn!("failed to serialize font favorites: {err:#}"),
    }
}

/// Toggles `family` in `favorites` (case-insensitive match), returning `true` when added
/// and `false` when removed.
pub fn toggle_font_favorite(favorites: &mut Vec<String>, family: &str) -> bool {
    let trimmed = family.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(idx) = favorites
        .iter()
        .position(|existing| existing.eq_ignore_ascii_case(trimmed))
    {
        favorites.remove(idx);
        false
    } else {
        favorites.push(trimmed.to_string());
        true
    }
}

pub fn is_font_favorite(favorites: &[String], family: &str) -> bool {
    favorites
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(family))
}

fn normalize_favorites(input: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in input {
        let trimmed = item.trim();
        if trimmed.is_empty()
            || out
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(trimmed))
        {
            continue;
        }
        out.push(trimmed.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_favorites_round_trip_and_toggle() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("font_favorites.json");

        let mut favs = load_font_favorites_at(&path);
        assert!(favs.is_empty());

        assert!(toggle_font_favorite(&mut favs, "Google Sans"));
        assert!(toggle_font_favorite(&mut favs, "Inter"));
        assert!(is_font_favorite(&favs, "google sans"));
        save_font_favorites_at(&path, &favs);

        let loaded = load_font_favorites_at(&path);
        assert_eq!(
            loaded,
            vec!["Google Sans".to_string(), "Inter".to_string()]
        );

        assert!(!toggle_font_favorite(&mut favs, "inter"));
        assert_eq!(favs, vec!["Google Sans".to_string()]);
    }
}
