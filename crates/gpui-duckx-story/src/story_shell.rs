//! Main `StoryApp` shell: WindowTitleBar, Story Sidebar, DeviceFrame stage, and ThemeInspector.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    Context, IntoElement, ParentElement, PathPromptOptions, Render, SharedString, Styled, Window,
    div, px,
};
use gpui_duckx::{
    AiKeyStatus, AiProvidersEvent, AiStatusTone, Badge, Button, Column, Divider, Elevation, Frame,
    FrameTokens, Row, SurfaceKind, Text, TextInput, Theme, ThemeCatalog, ThemeEditorEvent,
    ThemeEditorStatus, UI_FONT_FAMILY, WindowTitleBar, chrome_layout, init_with, save_theme_file,
    set_ui_theme, slugify_theme_name, to_hsla,
};

use crate::device_frame::DeviceFrame;
use crate::state::{DeviceMode, FloatingOverlayKind, StoryCategory, StoryId, StoryState};
use crate::stories::{
    bind, bind0, buttons, controls, copy_to_clipboard, desktop_extras, dialogs, islands, modals,
    motion, typography, widget_gallery,
};
use crate::theme_inspector::render_theme_inspector;

pub struct StoryApp {
    pub state: StoryState,
}

impl StoryApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let state = StoryState::new(cx);
        init_with(cx, state.theme.clone(), state.effective_density());
        gpui_duckx::apply_motion_preference(cx, state.motion_preference);
        Self { state }
    }

    pub fn sync_theme_global(&mut self, cx: &mut Context<Self>) {
        set_ui_theme(cx, self.state.theme.clone(), self.state.effective_density());
        cx.notify();
    }

    pub fn handle_ai_provider_event(
        &mut self,
        event: AiProvidersEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ai = &mut self.state.settings_props.ai_providers;
        match event {
            AiProvidersEvent::SelectProvider(id) => {
                ai.active_provider_id = id.clone();
                let proto = id.strip_prefix("builtin:").unwrap_or("lmstudio");
                ai.active_protocol_id = proto.to_string().into();
                ai.active_is_local = matches!(proto, "lmstudio" | "ollama");
                ai.show_ollama_options = proto == "ollama";
                ai.show_openrouter_options = proto == "openrouter";
                ai.default_server = match proto {
                    "ollama" => "http://127.0.0.1:11434/v1".into(),
                    "openai-compatible" => "https://api.openai.com/v1".into(),
                    "openrouter" => "https://openrouter.ai/api/v1".into(),
                    "gemini" => "https://generativelanguage.googleapis.com/v1beta".into(),
                    _ => "http://127.0.0.1:1234/v1".into(),
                };
                ai.status = None;
            }
            AiProvidersEvent::OpenAddProvider => {
                ai.add_provider_open = true;
                ai.add_provider_error = None;
            }
            AiProvidersEvent::CancelAddProvider => {
                ai.add_provider_open = false;
                ai.add_provider_draft = SharedString::default();
                ai.add_provider_error = None;
            }
            AiProvidersEvent::AddProviderDraftChanged(v) => {
                ai.add_provider_draft = v.into();
                ai.add_provider_error = None;
            }
            AiProvidersEvent::ConfirmAddProvider => {
                ai.add_provider_open = false;
            }
            AiProvidersEvent::CustomNameChanged(v) => ai.custom_name_draft = v.into(),
            AiProvidersEvent::CustomNameCommit(v) => ai.custom_name_draft = v.into(),
            AiProvidersEvent::SetCustomProtocol(v) => ai.active_protocol_id = v,
            AiProvidersEvent::SetCustomKeyEnv(v) => ai.custom_key_env = v.into(),
            AiProvidersEvent::DeleteCustomProvider => ai.active_is_custom = false,
            AiProvidersEvent::ServerChanged(v) => ai.server = v.into(),
            AiProvidersEvent::ResetServer => ai.server = SharedString::default(),
            AiProvidersEvent::ModelChanged(v) => ai.model = v.into(),
            AiProvidersEvent::SelectModel(v) => ai.model = v,
            AiProvidersEvent::ImageModelChanged(v) => ai.image_model = v.into(),
            AiProvidersEvent::SelectImageModel(v) => ai.image_model = v,
            AiProvidersEvent::ApiKeyChanged(v) => {
                ai.key_status = if v.trim().is_empty() {
                    AiKeyStatus::None
                } else {
                    AiKeyStatus::Saved
                };
                ai.api_key = v.into();
            }
            AiProvidersEvent::ToggleApiKeyVisible => ai.api_key_revealed = !ai.api_key_revealed,
            AiProvidersEvent::TestConnection => {
                ai.available_models = vec!["qwen3-8b".into(), "gemma-3-12b".into()];
                if ai.model.is_empty() {
                    ai.model = "qwen3-8b".into();
                }
                ai.status = Some((
                    AiStatusTone::Success,
                    "Connected — 2 models available (mock)".into(),
                ));
            }
            AiProvidersEvent::SetStreaming(on) => ai.streaming = on,
            AiProvidersEvent::MaxTokensChanged(v) => ai.max_tokens = v.into(),
            AiProvidersEvent::SetTimeoutSecs(s) => ai.timeout_secs = s,
            AiProvidersEvent::SetRetries(r) => ai.retries = r,
            AiProvidersEvent::ContextSizeChanged(v) => ai.context_size = v.into(),
            AiProvidersEvent::SetThink(on) => ai.think = on,
            AiProvidersEvent::OpenRouterAppNameChanged(v) => ai.openrouter_app_name = v.into(),
            AiProvidersEvent::OpenRouterRefererChanged(v) => ai.openrouter_referer = v.into(),
            AiProvidersEvent::OpenWebsite(url) => cx.open_url(url.as_ref()),
        }
        cx.notify();
    }

    pub fn handle_theme_editor_event(
        &mut self,
        event: ThemeEditorEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ThemeEditorEvent::SelectTheme(id) => {
                if self.state.select_theme(id.as_ref()) {
                    self.state.theme_status = None;
                    self.sync_theme_global(cx);
                }
            }
            ThemeEditorEvent::NameDraftChanged(draft) => {
                self.state.theme_name_draft = draft;
                self.state.refresh_dirty_flag();
                cx.notify();
            }
            ThemeEditorEvent::RenameCommit(raw) => {
                if self.state.active_is_read_only() {
                    return;
                }
                let trimmed = raw.trim().to_string();
                let Some(entry) = self.state.active_entry().cloned() else {
                    return;
                };
                if trimmed.is_empty() {
                    self.state.theme_name_draft = entry.name;
                    self.state.theme_status =
                        Some(ThemeEditorStatus::error("Theme name cannot be empty"));
                    self.state.refresh_dirty_flag();
                    cx.notify();
                    return;
                }
                if trimmed == entry.name {
                    self.state.theme_name_draft = entry.name;
                    self.state.refresh_dirty_flag();
                    cx.notify();
                    return;
                }
                if entry.theme != self.state.theme
                    && let Err(err) = self.state.catalog.save(&entry.id, self.state.theme.clone())
                {
                    self.state.theme_status =
                        Some(ThemeEditorStatus::error(format!("Save failed: {err:#}")));
                    cx.notify();
                    return;
                }
                match self.state.catalog.rename(&entry.id, &trimmed) {
                    Ok(updated) => {
                        self.state.active_theme_id = updated.id;
                        self.state.theme = updated.theme;
                        self.state.theme_name_draft = updated.name.clone();
                        self.state.theme_is_dirty = false;
                        self.state.theme_status = Some(ThemeEditorStatus::info(format!(
                            "Renamed to `{}`",
                            updated.name
                        )));
                        self.sync_theme_global(cx);
                    }
                    Err(err) => {
                        self.state.theme_status =
                            Some(ThemeEditorStatus::error(format!("Rename failed: {err:#}")));
                        cx.notify();
                    }
                }
            }
            ThemeEditorEvent::SetAppearance(appearance) => {
                self.state.theme.appearance = appearance;
                self.state.refresh_dirty_flag();
                self.sync_theme_global(cx);
            }
            ThemeEditorEvent::SelectSection(section) => {
                self.state.theme_editor_section = section;
                self.state.open_color_token = None;
                cx.notify();
            }
            ThemeEditorEvent::SetAccent(color) => {
                self.state.theme.set_accent(color);
                self.state.refresh_dirty_flag();
                self.sync_theme_global(cx);
            }
            ThemeEditorEvent::SetToken { path, value } => {
                self.state.theme.set(path.as_ref(), value);
                self.state.refresh_dirty_flag();
                self.sync_theme_global(cx);
            }
            ThemeEditorEvent::ResetToken(path) => {
                let current = self.state.theme.get(path.as_ref());
                let entry_val = self
                    .state
                    .active_entry()
                    .and_then(|e| e.theme.get(path.as_ref()));
                let base_val = Theme::base(self.state.theme.appearance).get(path.as_ref());
                let target = match (current, entry_val) {
                    (Some(cur), Some(saved)) if cur == saved => base_val,
                    (_, Some(saved)) => Some(saved),
                    (_, None) => base_val,
                };
                if let Some(val) = target {
                    self.state.theme.set(path.as_ref(), val);
                    self.state.refresh_dirty_flag();
                    self.sync_theme_global(cx);
                }
            }
            ThemeEditorEvent::SetFrameRules(rules) => {
                self.state.theme.set_frame_rules(rules);
                self.state.refresh_dirty_flag();
                self.sync_theme_global(cx);
            }
            ThemeEditorEvent::AutoFixFrame => {
                self.state.theme.frame = self.state.theme.frame.derived_from_small();
                self.state.refresh_dirty_flag();
                self.sync_theme_global(cx);
            }
            ThemeEditorEvent::ResetFrame => {
                self.state.theme.frame = FrameTokens::default();
                self.state.refresh_dirty_flag();
                self.sync_theme_global(cx);
            }
            ThemeEditorEvent::ToggleColorPicker(path) => {
                self.state.open_color_token = if self.state.open_color_token.as_ref() == Some(&path)
                {
                    None
                } else {
                    Some(path)
                };
                cx.notify();
            }
            ThemeEditorEvent::CloseColorPicker(path) => {
                if self.state.open_color_token.as_ref() == Some(&path) {
                    self.state.open_color_token = None;
                    cx.notify();
                }
            }
            ThemeEditorEvent::AddPaletteColor(color) => {
                if self.state.add_saved_color(color) {
                    cx.notify();
                }
            }
            ThemeEditorEvent::RemovePaletteColor(color) => {
                if self.state.remove_saved_color(color) {
                    cx.notify();
                }
            }
            ThemeEditorEvent::Save => {
                if self.state.active_is_read_only() {
                    match self.state.catalog.duplicate_theme(&self.state.theme, None) {
                        Ok(entry) => {
                            let name = entry.name.clone();
                            self.state.select_theme(&entry.id);
                            self.state.theme_status =
                                Some(ThemeEditorStatus::info(format!("Saved copy as `{name}`")));
                            self.sync_theme_global(cx);
                        }
                        Err(err) => {
                            self.state.theme_status = Some(ThemeEditorStatus::error(format!(
                                "Save copy failed: {err:#}"
                            )));
                            cx.notify();
                        }
                    }
                    return;
                }

                let active_id = self.state.active_theme_id.clone();
                let original_name = self
                    .state
                    .active_entry()
                    .map(|e| e.name.clone())
                    .unwrap_or_default();
                let draft = self.state.theme_name_draft.trim().to_string();
                let mut theme_to_save = self.state.theme.clone();
                if !draft.is_empty() {
                    theme_to_save.name = draft.clone();
                }

                match self.state.catalog.save(&active_id, theme_to_save) {
                    Ok(saved) => {
                        let final_entry = if !draft.is_empty() && draft != original_name {
                            match self.state.catalog.rename(&saved.id, &draft) {
                                Ok(renamed) => renamed,
                                Err(err) => {
                                    self.state.theme = saved.theme;
                                    self.state.theme_name_draft = saved.name;
                                    self.state.refresh_dirty_flag();
                                    self.state.theme_status = Some(ThemeEditorStatus::error(
                                        format!("Saved tokens, rename failed: {err:#}"),
                                    ));
                                    self.sync_theme_global(cx);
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
                        self.state.active_theme_id = final_entry.id;
                        self.state.theme = final_entry.theme;
                        self.state.theme_name_draft = final_entry.name;
                        self.state.theme_is_dirty = false;
                        self.state.theme_status =
                            Some(ThemeEditorStatus::info(format!("Saved `{label}`")));
                        self.sync_theme_global(cx);
                    }
                    Err(err) => {
                        self.state.theme_status =
                            Some(ThemeEditorStatus::error(format!("Save failed: {err:#}")));
                        cx.notify();
                    }
                }
            }
            ThemeEditorEvent::Duplicate => {
                match self.state.catalog.duplicate_theme(&self.state.theme, None) {
                    Ok(entry) => {
                        let name = entry.name.clone();
                        self.state.select_theme(&entry.id);
                        self.state.theme_status =
                            Some(ThemeEditorStatus::info(format!("Duplicated as `{name}`")));
                        self.sync_theme_global(cx);
                    }
                    Err(err) => {
                        self.state.theme_status = Some(ThemeEditorStatus::error(format!(
                            "Duplicate failed: {err:#}"
                        )));
                        cx.notify();
                    }
                }
            }
            ThemeEditorEvent::Delete => {
                if self.state.active_is_read_only() {
                    self.state.theme_status = Some(ThemeEditorStatus::error(
                        "Built-in presets cannot be deleted",
                    ));
                    cx.notify();
                    return;
                }
                let active_id = self.state.active_theme_id.clone();
                match self.state.catalog.delete(&active_id) {
                    Ok(removed) => {
                        let fallback = self
                            .state
                            .catalog
                            .get("builtin:duckx-light")
                            .or_else(|| self.state.catalog.entries().first())
                            .map(|e| e.id.clone());
                        if let Some(id) = fallback {
                            self.state.select_theme(&id);
                        }
                        self.state.theme_status = Some(ThemeEditorStatus::info(format!(
                            "Deleted `{}`",
                            removed.name
                        )));
                        self.sync_theme_global(cx);
                    }
                    Err(err) => {
                        self.state.theme_status =
                            Some(ThemeEditorStatus::error(format!("Delete failed: {err:#}")));
                        cx.notify();
                    }
                }
            }
            ThemeEditorEvent::Reload => {
                let issues = self.state.catalog.reload();
                let current_id = self.state.active_theme_id.clone();
                if !self.state.select_theme(&current_id)
                    && let Some(fallback) = self
                        .state
                        .catalog
                        .get("builtin:duckx-light")
                        .or_else(|| self.state.catalog.entries().first())
                        .map(|e| e.id.clone())
                {
                    self.state.select_theme(&fallback);
                }
                self.state.theme_status = Some(if issues.is_empty() {
                    ThemeEditorStatus::info("Reloaded theme catalog from disk")
                } else {
                    ThemeEditorStatus::error(format!(
                        "Reloaded with {} skipped file(s)",
                        issues.len()
                    ))
                });
                self.sync_theme_global(cx);
            }
            ThemeEditorEvent::ResetTheme => {
                self.state.reset_active_theme();
                self.state.theme_status = Some(ThemeEditorStatus::info("Reverted unsaved edits"));
                self.sync_theme_global(cx);
            }
            ThemeEditorEvent::OpenUserFolder => {
                if let Some(dir) = self.state.catalog.user_dir().map(PathBuf::from) {
                    let _ = std::fs::create_dir_all(&dir);
                    cx.reveal_path(&dir);
                }
            }
            ThemeEditorEvent::LoadFile => {
                cx.spawn(async move |this, cx| {
                    let rx = cx.update(|cx| {
                        cx.prompt_for_paths(PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple: false,
                            prompt: Some("Load Duckx Theme JSON".into()),
                        })
                    });
                    let result = rx.await;
                    if let Ok(Err(err)) = &result {
                        let message = format!("Couldn't open the file dialog: {err:#}");
                        let _ = this.update(cx, |this, cx| {
                            this.state.theme_status = Some(ThemeEditorStatus::error(message));
                            cx.notify();
                        });
                    }
                    if let Ok(Ok(Some(paths))) = result
                        && let Some(path) = paths.into_iter().next()
                    {
                        let _ = this.update(cx, |this, cx| {
                            match this.state.catalog.import_file(&path) {
                                Ok(entry) => {
                                    this.state.select_theme(&entry.id);
                                    this.state.theme_status = Some(ThemeEditorStatus::info(
                                        format!("Loaded `{}` from {}", entry.name, path.display()),
                                    ));
                                    this.sync_theme_global(cx);
                                }
                                Err(err) => {
                                    this.state.theme_status = Some(ThemeEditorStatus::error(
                                        format!("Failed to load {}: {err:#}", path.display()),
                                    ));
                                    cx.notify();
                                }
                            }
                        });
                    }
                })
                .detach();
            }
            ThemeEditorEvent::SaveAs => {
                let dir = self
                    .state
                    .catalog
                    .user_dir()
                    .map(PathBuf::from)
                    .unwrap_or_else(ThemeCatalog::default_user_themes_dir);
                let _ = std::fs::create_dir_all(&dir);
                let draft = self.state.theme_name_draft.trim().to_string();
                let mut theme_to_save = self.state.theme.clone();
                if !draft.is_empty() {
                    theme_to_save.name = draft;
                }
                let suggested = format!("{}.json", slugify_theme_name(&theme_to_save.name));

                cx.spawn(async move |this, cx| {
                    let rx = cx.update(|cx| cx.prompt_for_new_path(&dir, Some(&suggested)));
                    let result = rx.await;
                    if let Ok(Err(err)) = &result {
                        let message = format!("Couldn't open the file dialog: {err:#}");
                        let _ = this.update(cx, |this, cx| {
                            this.state.theme_status = Some(ThemeEditorStatus::error(message));
                            cx.notify();
                        });
                    }
                    if let Ok(Ok(Some(mut path))) = result {
                        if path.extension().is_none() {
                            path = path.with_extension("json");
                        }
                        let _ = this.update(cx, |this, cx| {
                            match save_theme_file(&theme_to_save, &path) {
                                Ok(()) => {
                                    this.state.catalog.reload();
                                    if let Some(entry) =
                                        this.state.catalog.find_by_path(&path).cloned()
                                    {
                                        this.state.select_theme(&entry.id);
                                    }
                                    this.state.theme_status = Some(ThemeEditorStatus::info(
                                        format!("Saved JSON to {}", path.display()),
                                    ));
                                    this.sync_theme_global(cx);
                                }
                                Err(err) => {
                                    this.state.theme_status = Some(ThemeEditorStatus::error(
                                        format!("Save As failed: {err:#}"),
                                    ));
                                    cx.notify();
                                }
                            }
                        });
                    }
                })
                .detach();
            }
        }
    }
}

impl Render for StoryApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui_duckx::begin_activatable_frame(window, cx);
        let theme = self.state.theme.clone();
        let density = self.state.effective_density();
        let chrome_gap = px(chrome_layout::CHROME_GAP);

        // TitleBar slots: Device Viewport Switcher (center) + Quick Theme / Inspector Toggle (right)
        let mut device_switch = Frame::medium()
            .transparent()
            .row()
            .theme(theme.clone())
            .density(density);
        for dev in DeviceMode::ALL {
            device_switch = device_switch.child(
                Button::new(dev.label())
                    .id(SharedString::from(format!("tb-dev-{}", dev.label())))
                    .compact()
                    .icon(dev.icon())
                    .selected(self.state.device == dev)
                    .on_click(bind0(cx, move |this, _, cx| {
                        this.state.device = dev;
                        this.sync_theme_global(cx);
                    }))
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let right_tools = Row::new()
            .gap_medium()
            .theme(theme.clone())
            .child(
                Button::new("Themes")
                    .id("tb-theme-editor")
                    .compact()
                    .icon("palette")
                    .selected(self.state.active_story == StoryId::ThemeEditor)
                    .on_click(bind0(cx, |this, _, cx| {
                        this.state.active_story = StoryId::ThemeEditor;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Button::new(if theme.appearance.is_dark() {
                    "Dark"
                } else {
                    "Light"
                })
                .id("tb-light-dark")
                .compact()
                .icon(if theme.appearance.is_dark() {
                    "moon"
                } else {
                    "sun"
                })
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.toggle_light_dark();
                    this.sync_theme_global(cx);
                }))
                .theme(theme.clone())
                .density(density),
            )
            .child(
                Button::new("Inspector")
                    .id("tb-inspector-toggle")
                    .compact()
                    .icon("adjustments-horizontal")
                    .selected(self.state.show_inspector)
                    .on_click(bind0(cx, |this, _, cx| {
                        this.state.show_inspector = !this.state.show_inspector;
                        cx.notify();
                    }))
                    .theme(theme.clone())
                    .density(density),
            );

        let title_bar = WindowTitleBar::new("gpui-duckx")
            .subtitle("Canvas & Floating Island UI Kit")
            .center_slot(device_switch)
            .right_slot(right_tools)
            .theme(theme.clone())
            .density(density);

        // Left navigation sidebar (Stories)
        let q = self.state.story_filter.trim().to_lowercase();
        let mut total_matched = 0usize;
        let mut nav_scroll = div()
            .id("stories-nav-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(theme.frame.large.padding));

        for cat in StoryCategory::ALL {
            let items: Vec<StoryId> = StoryId::ALL
                .into_iter()
                .filter(|s| s.category() == cat)
                .filter(|s| {
                    if q.is_empty() {
                        return true;
                    }
                    s.label().to_lowercase().contains(&q)
                        || s.file_path().to_lowercase().contains(&q)
                        || s.short_file().to_lowercase().contains(&q)
                        || s.crate_name().to_lowercase().contains(&q)
                })
                .collect();

            if items.is_empty() {
                continue;
            }
            total_matched += items.len();

            let mut group = Frame::medium()
                .transparent()
                .fill_width()
                .theme(theme.clone())
                .density(density);

            for story in items {
                group = group.child(
                    Button::list_row(story.label(), story.short_file())
                        .id(SharedString::from(format!("nav-{}", story.label())))
                        .icon(story.icon())
                        .selected(self.state.active_story == story)
                        .on_click(bind0(cx, move |this, _, cx| {
                            this.state.active_story = story;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                );
            }

            nav_scroll = nav_scroll.child(
                Column::new()
                    .fill()
                    .gap_medium()
                    .theme(theme.clone())
                    .child(
                        div().px(px(theme.frame.medium.padding)).child(
                            Text::new(cat.label())
                                .xs()
                                .semibold()
                                .muted()
                                .theme(theme.clone()),
                        ),
                    )
                    .child(group),
            );
        }

        if total_matched == 0 {
            nav_scroll = nav_scroll.child(
                Frame::medium()
                    .transparent()
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new("No matching components")
                            .sm()
                            .muted()
                            .theme(theme.clone()),
                    ),
            );
        }

        let count_badge = if q.is_empty() {
            format!("{}", StoryId::ALL.len())
        } else {
            format!("{total_matched}/{}", StoryId::ALL.len())
        };

        let active = self.state.active_story;
        let active_copy_ref = format!("{} ({})", active.label(), active.file_path());
        let active_copied = self
            .state
            .last_copied
            .as_deref()
            .is_some_and(|c| c == active_copy_ref || c == active.file_path());

        let sidebar = Frame::large()
            .surface(SurfaceKind::Panel)
            .elevation(Elevation::Dock)
            .width(px(272.0))
            .fill_height()
            .theme(theme.clone())
            .density(density)
            .child(
                Frame::medium()
                    .transparent()
                    .row()
                    .align_center()
                    .justify_between()
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new("Stories")
                            .md()
                            .semibold()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(
                        Badge::new(count_badge)
                            .filled(true)
                            .theme(theme.clone())
                            .density(density),
                    ),
            )
            .child(
                Frame::medium()
                    .transparent()
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        TextInput::new("sidebar-story-filter", self.state.story_filter.clone())
                            .icon("search")
                            .placeholder("Filter component or .rs…")
                            .clearable(true)
                            .focus_handle(self.state.story_filter_focus.clone())
                            .on_change(bind(cx, |this, filter, _, cx| {
                                this.state.story_filter = filter;
                                cx.notify();
                            }))
                            .theme(theme.clone())
                            .density(density),
                    ),
            )
            .child(Divider::horizontal().theme(theme.clone()))
            .child(nav_scroll)
            .child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(active.label())
                            .sm()
                            .semibold()
                            .active()
                            .theme(theme.clone()),
                    )
                    .child(
                        Text::new(active.file_path())
                            .xs()
                            .mono()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(
                        Button::new(if active_copied {
                            "Copied Name & Path!"
                        } else {
                            "Copy Name & Path"
                        })
                        .id("sidebar-copy-ref")
                        .compact()
                        .fill()
                        .icon(if active_copied { "check" } else { "copy" })
                        .selected(active_copied)
                        .on_click(bind0(cx, move |this, _, cx| {
                            copy_to_clipboard(this, active_copy_ref.clone(), cx);
                        }))
                        .theme(theme.clone())
                        .density(density),
                    ),
            );

        // Active story elements
        let story_elements = match self.state.active_story {
            StoryId::WidgetGallery => widget_gallery::render(self, cx),
            StoryId::Frame => typography::render_frame(self, cx),
            StoryId::Layout => typography::render_layout(self, cx),
            StoryId::Text => typography::render_text(self, cx),
            StoryId::Icon => typography::render_icon(self, cx),
            StoryId::Button => buttons::render(self, cx),
            StoryId::ToggleButton => controls::render_toggle_button(self, cx),
            StoryId::SegmentedControl => controls::render_segmented_control(self, cx),
            StoryId::Switch => controls::render_switch(self, cx),
            StoryId::Checkbox => controls::render_checkbox(self, cx),
            StoryId::Slider => controls::render_slider(self, cx),
            StoryId::NumberInput => controls::render_number_input(self, cx),
            StoryId::VectorInput => controls::render_vector_input(self, cx),
            StoryId::TextInput => controls::render_text_input(self, cx),
            StoryId::Dropdown => controls::render_dropdown(self, cx),
            StoryId::Combobox => controls::render_combobox(self, cx),
            StoryId::ColorPicker => controls::render_color_picker(self, cx),
            StoryId::Popover => controls::render_popover(self, cx),
            StoryId::Submenu => controls::render_submenu(self, cx),
            StoryId::Tooltip => controls::render_tooltip(self, cx),
            StoryId::Badge => controls::render_badge(self, cx),
            StoryId::Snackbar => controls::render_snackbar(self, cx),
            StoryId::ProgressBar => controls::render_progress_bar(self, cx),
            StoryId::Modal => controls::render_modal(self, cx),
            StoryId::Dialog => dialogs::render(self, cx),
            StoryId::Motion => motion::render(self, window, cx),
            StoryId::WindowTitleBar => islands::render_title_bar(self, cx),
            StoryId::ToolDock => islands::render_tool_dock(self, cx),
            StoryId::ObjectBar => islands::render_object_bar(self, cx),
            StoryId::ContextMenu => islands::render_context_menu(self, cx),
            StoryId::Selection => islands::render_selection(self, cx),
            StoryId::CanvasWorkspace => islands::render_canvas_workspace(self, cx),
            StoryId::Nodes => islands::render_nodes(self, cx),
            StoryId::ThemeEditor => modals::render_theme_editor(self, cx),
            StoryId::SettingsModal => modals::render_settings_modal(self, cx),
            StoryId::AssetsPanel => modals::render_assets_panel(self, cx),
            StoryId::FindModal => modals::render_find_modal(self, cx),
            StoryId::UpdateModal => desktop_extras::render_update_modal(self, cx),
            StoryId::ProcessManager => desktop_extras::render_process_manager(self, cx),
            StoryId::CanvasCards => desktop_extras::render_canvas_cards(self, cx),
        };

        let mut device_frame =
            DeviceFrame::new(self.state.device, theme.clone(), density).scrollable(true);
        for el in story_elements {
            device_frame = device_frame.child(el);
        }

        let mut body = div()
            .flex_1()
            .w_full()
            .overflow_hidden()
            .p(chrome_gap)
            .flex()
            .flex_row()
            .gap(chrome_gap)
            .child(sidebar)
            .child(device_frame);

        if self.state.show_inspector {
            body = body.child(render_theme_inspector(self, cx));
        }

        let mut root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_family(UI_FONT_FAMILY)
            .bg(to_hsla(theme.canvas.bg))
            .text_color(to_hsla(theme.text.primary))
            .child(title_bar)
            .child(body);

        if let Some(kind) = self.state.floating_overlay_kind {
            let geom = self.state.floating_overlay_geometry;
            let overlay: gpui::AnyElement = match kind {
                FloatingOverlayKind::Generic => controls::build_demo_floating_modal(
                    "window-floating-modal",
                    geom,
                    self.state.modal_demo_draggable,
                    self.state.modal_demo_resizable,
                    self,
                    cx,
                    |this, g, _, cx| {
                        this.state.floating_overlay_geometry = g;
                        cx.notify();
                    },
                    |this, _, cx| {
                        this.state.floating_overlay_kind = None;
                        cx.notify();
                    },
                )
                .into_any_element(),
                FloatingOverlayKind::Settings => modals::build_settings_modal_widget(
                    geom,
                    self,
                    cx,
                    |this, g, _, cx| {
                        this.state.floating_overlay_geometry = g;
                        cx.notify();
                    },
                    |this, _, cx| {
                        this.state.floating_overlay_kind = None;
                        cx.notify();
                    },
                )
                .into_any_element(),
                FloatingOverlayKind::Find => modals::build_find_modal_widget(
                    geom,
                    self,
                    cx,
                    |this, g, _, cx| {
                        this.state.floating_overlay_geometry = g;
                        cx.notify();
                    },
                    |this, _, cx| {
                        this.state.floating_overlay_kind = None;
                        cx.notify();
                    },
                )
                .into_any_element(),
            };
            root = root.child(overlay);
        }

        root
    }
}
