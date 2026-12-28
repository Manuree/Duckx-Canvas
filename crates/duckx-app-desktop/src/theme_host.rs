//! Active theme for the desktop app: catalog, working copy, override cache, and app config.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::SharedString;
use gpui_duckx::{
    AppConfig, Color, FrameTokens, GridStyle, LinearGradient, MotionPreference, SettingsModalProps,
    SettingsTab, Theme, ThemeCatalog, ThemeEditorEvent, ThemeEditorProps, ThemeEditorSection,
    ThemeEditorStatus, ThemeEntry, ThemeListItem, ThemeOverride, ThemeOverrides, UserColorPalette,
    sanitize_camera_smoothness, save_theme_file, slugify_theme_name,
};

const OVERRIDE_FLUSH_DELAY: Duration = Duration::from_millis(250);

pub enum ThemeEffect {
    Refresh,
    Import,
    Export,
    OpenFolder,
}

pub struct ThemeHost {
    catalog: ThemeCatalog,
    active_theme_id: String,
    pub theme: Theme,
    name_draft: String,
    dirty: bool,
    overrides: ThemeOverrides,
    config_path: PathBuf,
    overrides_path: PathBuf,
    palette_path: PathBuf,
    overrides_dirty: bool,
    last_override_edit_at: Option<Instant>,
    override_flush_scheduled: bool,
    section: ThemeEditorSection,
    open_color_token: Option<SharedString>,
    status: Option<ThemeEditorStatus>,
    pub settings_tab: SettingsTab,
    pub show_grid: bool,
    pub grid_style: GridStyle,
    /// Master snap toggle (gates Smart Guides / Snap to Point / Snap to Grid).
    pub snap_enabled: bool,
    /// Align to edges and centers while snapping.
    pub smart_guides: bool,
    /// Snap dragged points onto anchors.
    pub snap_to_point: bool,
    pub snap_to_grid: bool,
    pub show_node_wires: bool,
    pub topbar_recent_enabled: bool,
    pub panel_opacity: f32,
    pub bento_gap: f32,
    pub motion_preference: MotionPreference,
    pub camera_smoothness: f32,
    pub color_palette: UserColorPalette,
}

impl ThemeHost {
    pub fn load() -> Self {
        Self::load_from(
            ThemeCatalog::default_user_themes_dir(),
            AppConfig::default_path(),
            ThemeOverrides::default_path(),
            UserColorPalette::default_path(),
        )
    }

    pub(crate) fn load_from(
        themes_dir: PathBuf,
        config_path: PathBuf,
        overrides_path: PathBuf,
        palette_path: PathBuf,
    ) -> Self {
        let _ = std::fs::create_dir_all(&themes_dir);
        let catalog = ThemeCatalog::discover(&themes_dir);
        let config = AppConfig::load(&config_path);
        let overrides = ThemeOverrides::load(&overrides_path);
        let color_palette = UserColorPalette::load(&palette_path);
        let mut host = Self {
            catalog,
            active_theme_id: String::new(),
            theme: Theme::duckx_light(),
            name_draft: String::new(),
            dirty: false,
            overrides,
            config_path,
            overrides_path,
            palette_path,
            overrides_dirty: false,
            last_override_edit_at: None,
            override_flush_scheduled: false,
            section: ThemeEditorSection::Overview,
            open_color_token: None,
            status: None,
            settings_tab: SettingsTab::General,
            show_grid: config.show_grid,
            grid_style: config.grid_style,
            snap_enabled: config.snap_enabled,
            smart_guides: config.smart_guides,
            snap_to_point: config.snap_to_point,
            snap_to_grid: config.snap_to_grid,
            show_node_wires: config.show_node_wires,
            topbar_recent_enabled: config.topbar_recent_enabled,
            panel_opacity: 0.85,
            bento_gap: config.bento_gap,
            motion_preference: config.motion_preference,
            camera_smoothness: config.camera_smoothness,
            color_palette,
        };
        if !host.select_theme(&config.active_theme_id) {
            host.select_theme("builtin:duckx-light");
        }
        host
    }

    pub fn settings_props(&self) -> SettingsModalProps {
        SettingsModalProps {
            active_tab: self.settings_tab,
            show_grid: self.show_grid,
            grid_style: self.grid_style,
            snap_to_grid: self.snap_to_grid,
            topbar_recent_enabled: self.topbar_recent_enabled,
            panel_opacity: self.panel_opacity,
            bento_gap: self.bento_gap,
            motion_preference: self.motion_preference,
            camera_smoothness: self.camera_smoothness,
            ai_providers: Default::default(),
            models_plugins: Default::default(),
            accent_picker_open: false,
            theme_editor: self.editor_props(),
            shortcuts: gpui_duckx::default_shortcuts(),
            about: Default::default(),
        }
    }

    pub fn set_topbar_recent_enabled(&mut self, enabled: bool) {
        self.topbar_recent_enabled = enabled;
        self.remember();
    }

    pub fn set_show_grid(&mut self, enabled: bool) {
        self.show_grid = enabled;
        self.remember();
    }

    pub fn set_grid_style(&mut self, style: GridStyle) {
        self.grid_style = style;
        self.remember();
    }

    pub fn set_snap_enabled(&mut self, enabled: bool) {
        self.snap_enabled = enabled;
        self.remember();
    }

    pub fn set_smart_guides(&mut self, enabled: bool) {
        self.smart_guides = enabled;
        self.remember();
    }

    pub fn set_snap_to_point(&mut self, enabled: bool) {
        self.snap_to_point = enabled;
        self.remember();
    }

    pub fn set_snap_to_grid(&mut self, enabled: bool) {
        self.snap_to_grid = enabled;
        self.remember();
    }

    pub fn set_show_node_wires(&mut self, enabled: bool) {
        self.show_node_wires = enabled;
        self.remember();
    }

    pub fn set_bento_gap(&mut self, gap: f32) {
        self.bento_gap = gap.clamp(0.0, 512.0);
        self.remember();
    }

    pub fn set_motion_preference(&mut self, preference: MotionPreference) {
        self.motion_preference = preference;
        self.remember();
    }

    pub fn set_camera_smoothness(&mut self, value: f32) {
        self.camera_smoothness = sanitize_camera_smoothness(value);
        self.remember();
    }

    pub fn custom_palette_colors(&self) -> Vec<Color> {
        self.color_palette.colors().to_vec()
    }

    pub fn add_palette_color(&mut self, color: Color) -> bool {
        if !self.color_palette.add_color(color) {
            return false;
        }
        self.save_color_palette();
        true
    }

    pub fn remove_palette_color(&mut self, color: Color) -> bool {
        if !self.color_palette.remove_color(color) {
            return false;
        }
        self.save_color_palette();
        true
    }

    pub fn custom_palette_gradients(&self) -> Vec<LinearGradient> {
        self.color_palette.gradients().to_vec()
    }

    pub fn add_palette_gradient(&mut self, gradient: LinearGradient) -> bool {
        if !self.color_palette.add_gradient(gradient) {
            return false;
        }
        self.save_color_palette();
        true
    }

    pub fn remove_palette_gradient(&mut self, gradient: &LinearGradient) -> bool {
        if !self.color_palette.remove_gradient(gradient) {
            return false;
        }
        self.save_color_palette();
        true
    }

    fn save_color_palette(&self) {
        if let Err(err) = self.color_palette.save(&self.palette_path) {
            log::warn!("could not save user color palette: {err:#}");
        }
    }

    pub fn begin_override_flush_schedule(&mut self) -> bool {
        if !self.overrides_dirty || self.override_flush_scheduled {
            return false;
        }
        self.override_flush_scheduled = true;
        true
    }

    pub fn next_override_flush_delay(&self) -> Option<Duration> {
        if !self.overrides_dirty {
            return None;
        }
        self.last_override_edit_at.and_then(|t| {
            let elapsed = t.elapsed();
            (elapsed < OVERRIDE_FLUSH_DELAY).then(|| OVERRIDE_FLUSH_DELAY - elapsed)
        })
    }

    pub fn finish_override_flush_schedule(&mut self) {
        self.override_flush_scheduled = false;
        self.flush_overrides();
    }

    pub fn flush_overrides(&mut self) {
        if !self.overrides_dirty {
            return;
        }
        if let Err(err) = self.overrides.save(&self.overrides_path) {
            log::warn!("could not save theme overrides: {err:#}");
            return;
        }
        self.overrides_dirty = false;
        self.last_override_edit_at = None;
    }

    fn clear_override_and_flush(&mut self, theme_id: &str) {
        let removed = self.overrides.clear(theme_id);
        if removed || self.overrides_dirty {
            self.overrides_dirty = true;
            self.flush_overrides();
        }
    }

    fn sync_active_override(&mut self) {
        let Some(entry) = self.catalog.get(&self.active_theme_id) else {
            return;
        };
        if self
            .overrides
            .update_from_diff(&self.active_theme_id, &entry.theme, &self.theme)
        {
            self.overrides_dirty = true;
            self.last_override_edit_at = Some(Instant::now());
        }
    }

    pub fn handle(&mut self, event: ThemeEditorEvent) -> ThemeEffect {
        match event {
            ThemeEditorEvent::SelectTheme(id) => {
                self.flush_overrides();
                if self.select_theme(id.as_ref()) {
                    self.status = None;
                    self.remember();
                }
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::NameDraftChanged(draft) => {
                self.name_draft = draft;
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::RenameCommit(raw) => {
                self.rename(raw);
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::SetAppearance(appearance) => {
                self.theme.appearance = appearance;
                self.sync_active_override();
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::SelectSection(section) => {
                self.section = section;
                self.open_color_token = None;
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::SetAccent(color) => {
                self.theme.set_accent(color);
                self.sync_active_override();
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::SetToken { path, value } => {
                self.theme.set(path.as_ref(), value);
                self.sync_active_override();
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::ResetToken(path) => {
                self.reset_token(path.as_ref());
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::SetFrameRules(rules) => {
                self.theme.set_frame_rules(rules);
                self.sync_active_override();
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::AutoFixFrame => {
                self.theme.frame = self.theme.frame.derived_from_small();
                self.sync_active_override();
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::ResetFrame => {
                self.theme.frame = FrameTokens::default();
                self.sync_active_override();
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::ToggleColorPicker(path) => {
                self.open_color_token = if self.open_color_token.as_ref() == Some(&path) {
                    None
                } else {
                    Some(path)
                };
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::CloseColorPicker(path) => {
                if self.open_color_token.as_ref() == Some(&path) {
                    self.open_color_token = None;
                }
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::AddPaletteColor(color) => {
                self.add_palette_color(color);
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::RemovePaletteColor(color) => {
                self.remove_palette_color(color);
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::Save => {
                self.save_active();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::SaveAs => ThemeEffect::Export,
            ThemeEditorEvent::LoadFile => ThemeEffect::Import,
            ThemeEditorEvent::Reload => {
                self.reload();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::Duplicate => {
                self.duplicate();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::Delete => {
                self.delete_active();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::ResetTheme => {
                self.reset_active();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::OpenUserFolder => ThemeEffect::OpenFolder,
        }
    }

    pub fn export_target(&self) -> (PathBuf, String, Theme) {
        let dir = self
            .catalog
            .user_dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(ThemeCatalog::default_user_themes_dir);
        let mut theme = self.theme.clone();
        let draft = self.name_draft.trim();
        if !draft.is_empty() {
            theme.name = draft.to_string();
        }
        let suggested = format!("{}.json", slugify_theme_name(&theme.name));
        (dir, suggested, theme)
    }

    pub fn export_to(&mut self, path: &Path, theme: Theme) -> Result<(), String> {
        save_theme_file(&theme, path).map_err(|err| err.to_string())?;
        self.catalog.reload();
        if let Some(entry) = self.catalog.find_by_path(path).cloned() {
            self.clear_override_and_flush(&entry.id);
            self.select_theme(&entry.id);
            self.remember();
        }
        self.status = Some(ThemeEditorStatus::info(format!(
            "Saved JSON to {}",
            path.display()
        )));
        Ok(())
    }

    pub fn import_file(&mut self, path: &Path) -> Result<(), String> {
        let entry = self
            .catalog
            .import_file(path)
            .map_err(|err| err.to_string())?;
        let name = entry.name.clone();
        self.clear_override_and_flush(&entry.id);
        self.select_theme(&entry.id);
        self.remember();
        self.status = Some(ThemeEditorStatus::info(format!(
            "Loaded `{name}` from {}",
            path.display()
        )));
        Ok(())
    }

    pub fn user_dir(&self) -> Option<PathBuf> {
        self.catalog.user_dir().map(Path::to_path_buf)
    }

    fn editor_props(&self) -> ThemeEditorProps {
        ThemeEditorProps {
            themes: self
                .catalog
                .entries()
                .iter()
                .map(ThemeListItem::from_entry)
                .collect(),
            active_theme_id: Some(SharedString::from(self.active_theme_id.clone())),
            active_is_read_only: self
                .catalog
                .get(&self.active_theme_id)
                .is_none_or(ThemeEntry::is_read_only),
            is_dirty: self.dirty,
            theme_name_draft: SharedString::from(self.name_draft.clone()),
            active_section: self.section,
            open_color_token: self.open_color_token.clone(),
            custom_palette_colors: self.custom_palette_colors(),
            status_message: self.status.clone(),
            user_themes_dir: self
                .catalog
                .user_dir()
                .map(|path| SharedString::from(path.display().to_string())),
        }
    }

    fn select_theme(&mut self, id: &str) -> bool {
        let Some(entry) = self.catalog.get(id).cloned() else {
            return false;
        };
        self.active_theme_id = entry.id.clone();
        self.theme = self.overrides.apply_to(&entry.id, &entry.theme);
        self.name_draft = entry.name;
        self.open_color_token = None;
        self.refresh_dirty();
        true
    }

    fn remember(&self) {
        let config = AppConfig {
            active_theme_id: self.active_theme_id.clone(),
            topbar_recent_enabled: self.topbar_recent_enabled,
            show_grid: self.show_grid,
            grid_style: self.grid_style,
            snap_enabled: self.snap_enabled,
            smart_guides: self.smart_guides,
            snap_to_point: self.snap_to_point,
            snap_to_grid: self.snap_to_grid,
            show_node_wires: self.show_node_wires,
            bento_gap: self.bento_gap,
            motion_preference: self.motion_preference,
            camera_smoothness: self.camera_smoothness,
        };
        if let Err(err) = config.save(&self.config_path) {
            log::warn!("could not remember the active theme: {err:#}");
        }
    }

    fn refresh_dirty(&mut self) {
        self.dirty = match self.catalog.get(&self.active_theme_id) {
            Some(entry) => {
                !ThemeOverride::diff(&entry.theme, &self.theme).is_empty()
                    || (!entry.is_read_only() && self.name_draft.trim() != entry.name)
            }
            None => true,
        };
    }

    fn reset_active(&mut self) {
        if let Some(entry) = self.catalog.get(&self.active_theme_id).cloned() {
            let is_read_only = entry.is_read_only();
            self.clear_override_and_flush(&entry.id);
            self.theme = entry.theme;
            self.name_draft = entry.name;
            self.dirty = false;
            self.open_color_token = None;
            let msg = if is_read_only {
                "Reset to built-in defaults"
            } else {
                "Reverted unsaved edits"
            };
            self.status = Some(ThemeEditorStatus::info(msg));
        }
    }

    fn reset_token(&mut self, path: &str) {
        let current = self.theme.get(path);
        let saved = self
            .catalog
            .get(&self.active_theme_id)
            .and_then(|entry| entry.theme.get(path));
        let base = Theme::base(self.theme.appearance).get(path);
        let target = match (current, saved) {
            (Some(cur), Some(saved)) if cur == saved => base,
            (_, Some(saved)) => Some(saved),
            (_, None) => base,
        };
        if let Some(value) = target {
            self.theme.set(path, value);
            self.sync_active_override();
            self.refresh_dirty();
        }
    }

    fn save_active(&mut self) {
        if self
            .catalog
            .get(&self.active_theme_id)
            .is_none_or(ThemeEntry::is_read_only)
        {
            let prev_id = self.active_theme_id.clone();
            match self.catalog.duplicate_theme(&self.theme, None) {
                Ok(entry) => {
                    let name = entry.name.clone();
                    self.clear_override_and_flush(&prev_id);
                    self.select_theme(&entry.id);
                    self.remember();
                    self.status = Some(ThemeEditorStatus::info(format!("Saved copy as `{name}`")));
                }
                Err(err) => {
                    self.status = Some(ThemeEditorStatus::error(format!(
                        "Save copy failed: {err:#}"
                    )));
                }
            }
            return;
        }
        let active_id = self.active_theme_id.clone();
        let original_name = self
            .catalog
            .get(&active_id)
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        let draft = self.name_draft.trim().to_string();
        let mut theme = self.theme.clone();
        if !draft.is_empty() {
            theme.name = draft.clone();
        }
        match self.catalog.save(&active_id, theme) {
            Ok(saved) => {
                let final_entry = if !draft.is_empty() && draft != original_name {
                    match self.catalog.rename(&saved.id, &draft) {
                        Ok(renamed) => renamed,
                        Err(err) => {
                            self.theme = saved.theme;
                            self.name_draft = saved.name;
                            self.clear_override_and_flush(&active_id);
                            self.refresh_dirty();
                            self.status = Some(ThemeEditorStatus::error(format!(
                                "Saved tokens, rename failed: {err:#}"
                            )));
                            return;
                        }
                    }
                } else {
                    saved
                };
                let label = final_entry
                    .file_name()
                    .unwrap_or(&final_entry.name)
                    .to_string();
                self.active_theme_id = final_entry.id;
                self.theme = final_entry.theme;
                self.name_draft = final_entry.name;
                self.dirty = false;
                self.clear_override_and_flush(&active_id);
                if self.active_theme_id != active_id {
                    let new_id = self.active_theme_id.clone();
                    self.clear_override_and_flush(&new_id);
                }
                self.remember();
                self.status = Some(ThemeEditorStatus::info(format!("Saved `{label}`")));
            }
            Err(err) => {
                self.status = Some(ThemeEditorStatus::error(format!("Save failed: {err:#}")));
            }
        }
    }

    fn duplicate(&mut self) {
        self.flush_overrides();
        match self.catalog.duplicate_theme(&self.theme, None) {
            Ok(entry) => {
                let name = entry.name.clone();
                self.select_theme(&entry.id);
                self.remember();
                self.status = Some(ThemeEditorStatus::info(format!("Duplicated as `{name}`")));
            }
            Err(err) => {
                self.status = Some(ThemeEditorStatus::error(format!(
                    "Duplicate failed: {err:#}"
                )));
            }
        }
    }

    fn delete_active(&mut self) {
        if self
            .catalog
            .get(&self.active_theme_id)
            .is_none_or(ThemeEntry::is_read_only)
        {
            self.status = Some(ThemeEditorStatus::error(
                "Built-in presets cannot be deleted",
            ));
            return;
        }
        let active_id = self.active_theme_id.clone();
        match self.catalog.delete(&active_id) {
            Ok(removed) => {
                self.clear_override_and_flush(&active_id);
                let fallback = self
                    .catalog
                    .get("builtin:duckx-light")
                    .or_else(|| self.catalog.entries().first())
                    .map(|entry| entry.id.clone());
                if let Some(id) = fallback {
                    self.select_theme(&id);
                    self.remember();
                }
                self.status = Some(ThemeEditorStatus::info(format!(
                    "Deleted `{}`",
                    removed.name
                )));
            }
            Err(err) => {
                self.status = Some(ThemeEditorStatus::error(format!("Delete failed: {err:#}")));
            }
        }
    }

    fn reload(&mut self) {
        let issues = self.catalog.reload();
        let current = self.active_theme_id.clone();
        if !self.select_theme(&current)
            && let Some(fallback) = self
                .catalog
                .get("builtin:duckx-light")
                .or_else(|| self.catalog.entries().first())
                .map(|entry| entry.id.clone())
        {
            self.select_theme(&fallback);
            self.remember();
        }
        self.status = Some(if issues.is_empty() {
            ThemeEditorStatus::info("Reloaded theme catalog from disk")
        } else {
            ThemeEditorStatus::error(format!("Reloaded with {} skipped file(s)", issues.len()))
        });
    }

    fn rename(&mut self, raw: String) {
        if self
            .catalog
            .get(&self.active_theme_id)
            .is_none_or(ThemeEntry::is_read_only)
        {
            return;
        }
        let trimmed = raw.trim().to_string();
        let Some(entry) = self.catalog.get(&self.active_theme_id).cloned() else {
            return;
        };
        if trimmed.is_empty() || trimmed == entry.name {
            self.name_draft = entry.name;
            self.refresh_dirty();
            if trimmed.is_empty() {
                self.status = Some(ThemeEditorStatus::error("Theme name cannot be empty"));
            }
            return;
        }
        if entry.theme != self.theme {
            if let Err(err) = self.catalog.save(&entry.id, self.theme.clone()) {
                self.status = Some(ThemeEditorStatus::error(format!("Save failed: {err:#}")));
                return;
            }
            self.clear_override_and_flush(&entry.id);
        }
        match self.catalog.rename(&entry.id, &trimmed) {
            Ok(updated) => {
                self.active_theme_id = updated.id;
                self.theme = updated.theme;
                self.name_draft = updated.name.clone();
                self.dirty = false;
                self.clear_override_and_flush(&entry.id);
                if self.active_theme_id != entry.id {
                    let new_id = self.active_theme_id.clone();
                    self.clear_override_and_flush(&new_id);
                }
                self.remember();
                self.status = Some(ThemeEditorStatus::info(format!(
                    "Renamed to `{}`",
                    updated.name
                )));
            }
            Err(err) => {
                self.status = Some(ThemeEditorStatus::error(format!("Rename failed: {err:#}")));
            }
        }
    }
}

impl Drop for ThemeHost {
    fn drop(&mut self) {
        self.flush_overrides();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use gpui_duckx::{Appearance, TokenValue};

    use super::*;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(1);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "duckx_theme_host_test_{label}_{}_{}",
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }

        fn load_host(&self) -> ThemeHost {
            ThemeHost::load_from(
                self.0.join("themes"),
                self.0.join("config.json"),
                self.0.join("theme_overrides.json"),
                self.0.join("color_palette.json"),
            )
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn builtin_theme_edits_persist_via_override_cache_without_saving_user_copy() {
        let dir = TempDirGuard::new("builtin_persist");
        {
            let mut host = dir.load_host();
            host.handle(ThemeEditorEvent::SelectTheme("builtin:duckx-dark".into()));
            host.handle(ThemeEditorEvent::SetAccent(Color::hex(0x56cfe1)));
            host.handle(ThemeEditorEvent::SetToken {
                path: "panel.opacity".into(),
                value: TokenValue::Number(0.68),
            });
            host.handle(ThemeEditorEvent::SetAppearance(Appearance::Light));
            assert!(host.dirty);
            host.flush_overrides();
        }

        let host = dir.load_host();
        assert_eq!(host.active_theme_id, "builtin:duckx-dark");
        assert!(host.dirty);
        assert_eq!(host.theme.accent, Color::hex(0x56cfe1));
        assert_eq!(host.theme.panel.opacity, 0.68);
        assert_eq!(host.theme.appearance, Appearance::Light);
        assert_eq!(host.catalog.user_themes().count(), 0);
    }

    #[test]
    fn switching_between_builtins_preserves_each_themes_overrides_independently() {
        let dir = TempDirGuard::new("switch_preserve");
        {
            let mut host = dir.load_host();
            host.handle(ThemeEditorEvent::SelectTheme("builtin:duckx-light".into()));
            host.handle(ThemeEditorEvent::SetAccent(Color::hex(0xff7f6e)));

            host.handle(ThemeEditorEvent::SelectTheme("builtin:duckx-dark".into()));
            host.handle(ThemeEditorEvent::SetAccent(Color::hex(0x5dd39e)));
            host.flush_overrides();
        }

        let mut host = dir.load_host();
        assert_eq!(host.active_theme_id, "builtin:duckx-dark");
        assert_eq!(host.theme.accent, Color::hex(0x5dd39e));

        host.handle(ThemeEditorEvent::SelectTheme("builtin:duckx-light".into()));
        assert_eq!(host.theme.accent, Color::hex(0xff7f6e));
        assert!(host.dirty);
    }

    #[test]
    fn reset_theme_on_customized_builtin_clears_cached_override() {
        let dir = TempDirGuard::new("reset_builtin");
        {
            let mut host = dir.load_host();
            host.handle(ThemeEditorEvent::SelectTheme("builtin:duckx-dark".into()));
            host.handle(ThemeEditorEvent::SetAccent(Color::hex(0xc77dff)));
            host.flush_overrides();
            assert!(host.dirty);

            host.handle(ThemeEditorEvent::ResetTheme);
            assert!(!host.dirty);
        }

        let host = dir.load_host();
        assert_eq!(host.active_theme_id, "builtin:duckx-dark");
        assert!(!host.dirty);
        assert_eq!(
            host.theme.accent,
            host.catalog
                .get("builtin:duckx-dark")
                .unwrap()
                .theme
                .accent
        );
    }

    #[test]
    fn save_copy_on_customized_builtin_promotes_to_user_theme_and_clears_override() {
        let dir = TempDirGuard::new("save_copy");
        let saved_id;
        {
            let mut host = dir.load_host();
            host.handle(ThemeEditorEvent::SelectTheme("builtin:duckx-dark".into()));
            host.handle(ThemeEditorEvent::SetAccent(Color::hex(0x56cfe1)));
            host.flush_overrides();

            host.handle(ThemeEditorEvent::Save);
            saved_id = host.active_theme_id.clone();
            assert!(saved_id.starts_with("user:"));
            assert!(!host.dirty);
            assert_eq!(host.theme.accent, Color::hex(0x56cfe1));
        }

        let mut host = dir.load_host();
        assert_eq!(host.active_theme_id, saved_id);
        assert_eq!(host.theme.accent, Color::hex(0x56cfe1));
        assert!(!host.dirty);

        host.handle(ThemeEditorEvent::SelectTheme("builtin:duckx-dark".into()));
        assert!(!host.dirty);
        assert_eq!(
            host.theme.accent,
            host.catalog
                .get("builtin:duckx-dark")
                .unwrap()
                .theme
                .accent
        );
    }

    #[test]
    fn user_theme_unsaved_edit_persists_until_save_commits_to_disk() {
        let dir = TempDirGuard::new("user_draft");
        let user_id;
        {
            let mut host = dir.load_host();
            host.handle(ThemeEditorEvent::SelectTheme("builtin:duckx-dark".into()));
            host.handle(ThemeEditorEvent::Duplicate);
            user_id = host.active_theme_id.clone();

            host.handle(ThemeEditorEvent::SetAccent(Color::hex(0xffbf69)));
            assert!(host.dirty);
            host.flush_overrides();
        }

        {
            let mut host = dir.load_host();
            assert_eq!(host.active_theme_id, user_id);
            assert!(host.dirty);
            assert_eq!(host.theme.accent, Color::hex(0xffbf69));

            host.handle(ThemeEditorEvent::Save);
            assert!(!host.dirty);
        }

        let host = dir.load_host();
        assert_eq!(host.active_theme_id, user_id);
        assert!(!host.dirty);
        assert_eq!(host.theme.accent, Color::hex(0xffbf69));
    }

    #[test]
    fn canvas_and_snap_preferences_persist_across_reloads() {
        let dir = TempDirGuard::new("canvas_prefs");
        {
            let mut host = dir.load_host();
            host.set_show_grid(false);
            host.set_grid_style(GridStyle::Dots);
            host.set_snap_enabled(false);
            host.set_smart_guides(false);
            host.set_snap_to_point(false);
            host.set_snap_to_grid(true);
            host.set_show_node_wires(false);
            host.set_topbar_recent_enabled(true);
            host.set_bento_gap(28.0);
            host.set_camera_smoothness(0.8);
        }

        let host = dir.load_host();
        assert!(!host.show_grid);
        assert_eq!(host.grid_style, GridStyle::Dots);
        assert!(!host.snap_enabled);
        assert!(!host.smart_guides);
        assert!(!host.snap_to_point);
        assert!(host.snap_to_grid);
        assert!(!host.show_node_wires);
        assert!(host.topbar_recent_enabled);
        assert_eq!(host.bento_gap, 28.0);
        assert!((host.camera_smoothness - 0.8).abs() < 1e-6);
    }
}
