//! Active theme for the desktop app: catalog, working copy, and app config.

use std::path::{Path, PathBuf};

use gpui::SharedString;
use gpui_duckx::{
    AppConfig, Color, FrameTokens, LinearGradient, SettingsModalProps, SettingsTab, Theme,
    ThemeCatalog, ThemeEditorEvent, ThemeEditorProps, ThemeEditorSection, ThemeEditorStatus,
    ThemeEntry, ThemeListItem, UserColorPalette, save_theme_file, slugify_theme_name,
};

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
    section: ThemeEditorSection,
    open_color_token: Option<SharedString>,
    status: Option<ThemeEditorStatus>,
    pub settings_tab: SettingsTab,
    pub show_grid: bool,
    /// Master snap toggle (gates Smart Guides / Snap to Point / Snap to Grid).
    pub snap_enabled: bool,
    /// Align to edges and centers while snapping.
    pub smart_guides: bool,
    /// Snap dragged points onto anchors.
    pub snap_to_point: bool,
    pub snap_to_grid: bool,
    pub topbar_recent_enabled: bool,
    pub panel_opacity: f32,
    pub bento_gap: f32,
    pub color_palette: UserColorPalette,
}

impl ThemeHost {
    pub fn load() -> Self {
        let dir = ThemeCatalog::default_user_themes_dir();
        let _ = std::fs::create_dir_all(&dir);
        let catalog = ThemeCatalog::discover(&dir);
        let config = AppConfig::load(AppConfig::default_path());
        let color_palette = UserColorPalette::load(UserColorPalette::default_path());
        let mut host = Self {
            catalog,
            active_theme_id: String::new(),
            theme: Theme::duckx_light(),
            name_draft: String::new(),
            dirty: false,
            section: ThemeEditorSection::Overview,
            open_color_token: None,
            status: None,
            settings_tab: SettingsTab::Appearance,
            show_grid: true,
            // VectorCraft defaults: Smart Guides + Snap to Point on, Snap to Grid off.
            snap_enabled: true,
            smart_guides: true,
            snap_to_point: true,
            snap_to_grid: false,
            topbar_recent_enabled: config.topbar_recent_enabled,
            panel_opacity: 0.85,
            bento_gap: gpui_duckx::chrome_layout::CANVAS_BENTO_GAP,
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
            snap_to_grid: self.snap_to_grid,
            topbar_recent_enabled: self.topbar_recent_enabled,
            panel_opacity: self.panel_opacity,
            bento_gap: self.bento_gap,
            ai_providers: Default::default(),
            accent_picker_open: false,
            theme_editor: self.editor_props(),
            about: Default::default(),
        }
    }

    pub fn set_topbar_recent_enabled(&mut self, enabled: bool) {
        self.topbar_recent_enabled = enabled;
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
        if let Err(err) = self.color_palette.save(UserColorPalette::default_path()) {
            log::warn!("could not save user color palette: {err:#}");
        }
    }

    pub fn handle(&mut self, event: ThemeEditorEvent) -> ThemeEffect {
        match event {
            ThemeEditorEvent::SelectTheme(id) => {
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
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::SetToken { path, value } => {
                self.theme.set(path.as_ref(), value);
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::ResetToken(path) => {
                self.reset_token(path.as_ref());
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::SetFrameRules(rules) => {
                self.theme.set_frame_rules(rules);
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::AutoFixFrame => {
                self.theme.frame = self.theme.frame.derived_from_small();
                self.refresh_dirty();
                ThemeEffect::Refresh
            }
            ThemeEditorEvent::ResetFrame => {
                self.theme.frame = FrameTokens::default();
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
                self.status = Some(ThemeEditorStatus::info("Reverted unsaved edits"));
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
        self.active_theme_id = entry.id;
        self.theme = entry.theme;
        self.name_draft = self.theme.name.clone();
        self.dirty = false;
        self.open_color_token = None;
        true
    }

    fn remember(&self) {
        let config = AppConfig {
            active_theme_id: self.active_theme_id.clone(),
            topbar_recent_enabled: self.topbar_recent_enabled,
        };
        if let Err(err) = config.save(AppConfig::default_path()) {
            log::warn!("could not remember the active theme: {err:#}");
        }
    }

    fn refresh_dirty(&mut self) {
        self.dirty = match self.catalog.get(&self.active_theme_id) {
            Some(entry) => {
                entry.theme != self.theme
                    || (!entry.is_read_only() && self.name_draft.trim() != entry.name)
            }
            None => true,
        };
    }

    fn reset_active(&mut self) {
        if let Some(entry) = self.catalog.get(&self.active_theme_id).cloned() {
            self.theme = entry.theme;
            self.name_draft = entry.name;
            self.dirty = false;
            self.open_color_token = None;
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
            self.refresh_dirty();
        }
    }

    fn save_active(&mut self) {
        if self
            .catalog
            .get(&self.active_theme_id)
            .is_none_or(ThemeEntry::is_read_only)
        {
            match self.catalog.duplicate_theme(&self.theme, None) {
                Ok(entry) => {
                    let name = entry.name.clone();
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
                self.remember();
                self.status = Some(ThemeEditorStatus::info(format!("Saved `{label}`")));
            }
            Err(err) => {
                self.status = Some(ThemeEditorStatus::error(format!("Save failed: {err:#}")));
            }
        }
    }

    fn duplicate(&mut self) {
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
        if entry.theme != self.theme
            && let Err(err) = self.catalog.save(&entry.id, self.theme.clone())
        {
            self.status = Some(ThemeEditorStatus::error(format!("Save failed: {err:#}")));
            return;
        }
        match self.catalog.rename(&entry.id, &trimmed) {
            Ok(updated) => {
                self.active_theme_id = updated.id;
                self.theme = updated.theme;
                self.name_draft = updated.name.clone();
                self.dirty = false;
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
