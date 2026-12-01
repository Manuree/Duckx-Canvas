//! Unicode Emoji catalog, single-glyph filter, search matching, and persistent recents.
//!
//! Stores per-user recent emojis in `<config_dir>/emoji.json`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::custom_svg::dedup_recent_in_place;
use crate::style_store::config_dir;

pub const MAX_RECENT_EMOJIS: usize = 10;

const EMOJI_SETTINGS_FILE: &str = "emoji.json";

pub fn emoji_settings_path() -> PathBuf {
    config_dir().join(EMOJI_SETTINGS_FILE)
}

#[derive(Clone, Debug)]
pub struct EmojiEntry {
    pub glyph: &'static str,
    pub name: &'static str,
    pub name_lower: String,
    pub shortcodes_lower: Vec<String>,
    pub group_lower: &'static str,
}

/// Filters out multi-codepoint / ZWJ sequences and regional-indicator pairs that
/// DirectWrite/GPUI can paint as overlapping glyphs inside a single cell.
pub fn emoji_renders_as_single_glyph(emoji: &str) -> bool {
    let mut scalars = emoji
        .chars()
        .filter(|c| !matches!(*c, '\u{FE0F}' | '\u{FE0E}'));
    matches!((scalars.next(), scalars.next()), (Some(_), None))
}

fn group_search_label(group: emojis::Group) -> &'static str {
    match group {
        emojis::Group::SmileysAndEmotion => "smileys & emotion",
        emojis::Group::PeopleAndBody => "people & body",
        emojis::Group::AnimalsAndNature => "animals & nature",
        emojis::Group::FoodAndDrink => "food & drink",
        emojis::Group::TravelAndPlaces => "travel & places",
        emojis::Group::Activities => "activities",
        emojis::Group::Objects => "objects",
        emojis::Group::Symbols => "symbols",
        emojis::Group::Flags => "flags",
    }
}

pub fn emoji_catalog() -> &'static [EmojiEntry] {
    static CATALOG: OnceLock<Vec<EmojiEntry>> = OnceLock::new();
    CATALOG
        .get_or_init(|| {
            let max_unicode = emojis::UnicodeVersion::new(16, 0);
            emojis::iter()
                .filter(|e| e.unicode_version() < max_unicode)
                .filter(|e| emoji_renders_as_single_glyph(e.as_str()))
                .map(|e| EmojiEntry {
                    glyph: e.as_str(),
                    name: e.name(),
                    name_lower: e.name().to_ascii_lowercase(),
                    shortcodes_lower: e
                        .shortcodes()
                        .map(|sc| sc.to_ascii_lowercase())
                        .collect(),
                    group_lower: group_search_label(e.group()),
                })
                .collect()
        })
        .as_slice()
}

pub fn filter_emojis(query: &str) -> Vec<&'static EmojiEntry> {
    let q = query.trim().to_ascii_lowercase();
    let catalog = emoji_catalog();
    if q.is_empty() {
        return catalog.iter().collect();
    }
    catalog
        .iter()
        .filter(|entry| {
            entry.name_lower.contains(&q)
                || entry.group_lower.contains(&q)
                || entry.shortcodes_lower.iter().any(|sc| sc.contains(&q))
                || entry.glyph == query.trim()
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmojiSettings {
    #[serde(default)]
    pub recent: Vec<String>,
}

fn load_emoji_settings_from(path: &Path) -> EmojiSettings {
    let Ok(raw) = fs::read_to_string(path) else {
        return EmojiSettings::default();
    };
    match serde_json::from_str::<EmojiSettings>(&raw) {
        Ok(mut settings) => {
            dedup_recent_in_place(&mut settings.recent, MAX_RECENT_EMOJIS);
            settings
        }
        Err(err) => {
            log::warn!("failed to parse {}: {err:#}", path.display());
            EmojiSettings::default()
        }
    }
}

fn save_emoji_settings_to(path: &Path, settings: &EmojiSettings) {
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
        Err(err) => log::warn!("failed to serialize emoji settings: {err:#}"),
    }
}

pub struct EmojiLibrary {
    settings_path: PathBuf,
    pub settings: EmojiSettings,
}

impl EmojiLibrary {
    pub fn load() -> Self {
        Self::with_path(emoji_settings_path())
    }

    pub fn with_path(settings_path: PathBuf) -> Self {
        let settings = load_emoji_settings_from(&settings_path);
        Self {
            settings_path,
            settings,
        }
    }

    pub fn recent_emojis(&self) -> Vec<&'static EmojiEntry> {
        let catalog = emoji_catalog();
        let mut seen = HashSet::new();
        self.settings
            .recent
            .iter()
            .filter(|glyph| emoji_renders_as_single_glyph(glyph))
            .filter_map(|glyph| {
                if !seen.insert(glyph.as_str()) {
                    return None;
                }
                catalog.iter().find(|entry| entry.glyph == glyph.as_str())
            })
            .collect()
    }

    pub fn note_used(&mut self, glyph: &str) {
        if glyph.is_empty() || !emoji_renders_as_single_glyph(glyph) {
            return;
        }
        self.settings.recent.retain(|item| item != glyph);
        self.settings.recent.insert(0, glyph.to_string());
        self.settings.recent.truncate(MAX_RECENT_EMOJIS);
        save_emoji_settings_to(&self.settings_path, &self.settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_settings_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duckx-emoji-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("emoji.json")
    }

    #[test]
    fn single_glyph_filter_rejects_zwj_and_accepts_variation_selector() {
        assert!(emoji_renders_as_single_glyph("😀"));
        assert!(emoji_renders_as_single_glyph("❤️"));
        assert!(!emoji_renders_as_single_glyph("👨‍👩‍👧‍👦"));
        assert!(!emoji_renders_as_single_glyph("🇺🇸"));
        assert!(!emoji_renders_as_single_glyph(""));
    }

    #[test]
    fn catalog_and_search_find_expected_emojis() {
        let all = filter_emojis("");
        assert!(all.len() > 500);
        assert!(filter_emojis("fire").iter().any(|e| e.glyph == "🔥"));
        assert!(filter_emojis("rocket").iter().any(|e| e.glyph == "🚀"));
        assert!(filter_emojis("heart").iter().any(|e| e.name_lower.contains("heart")));
        assert!(!filter_emojis("food").is_empty());
    }

    #[test]
    fn recent_emoji_persistence_round_trips_and_caps_at_max() {
        let path = temp_settings_path("recent");
        let mut lib = EmojiLibrary::with_path(path.clone());
        let samples = ["😀", "😂", "🔥", "🚀", "✨", "🎉", "❤️", "👍", "🙌", "🦆", "🌟", "💡"];
        for g in samples {
            lib.note_used(g);
        }
        lib.note_used("🔥");

        let recents = lib.recent_emojis();
        assert_eq!(recents.len(), MAX_RECENT_EMOJIS);
        assert_eq!(recents[0].glyph, "🔥");
        assert_eq!(recents[1].glyph, "💡");

        let reloaded = EmojiLibrary::with_path(path.clone());
        assert_eq!(reloaded.settings.recent, lib.settings.recent);

        if let Some(parent) = path.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}
