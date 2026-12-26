//! AI-powered translation tool for Text objects (`Payload::Text`).
//!
//! Opens a centered [`Modal`] from the Text `ObjectBar` or right-click context menu:
//! - Source language (`Auto-detect` or explicit language) -> Target language, with swap
//! - Optional faster/lighter model override per provider (or fallback to main model)
//! - Always places the translated Text object below the original in one undo step
//! - Background execution tracked in [`TaskManager`] (`TaskKind::AiRequest`) + on-canvas progress

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, div, px,
};
use gpui_duckx::{
    Button, Density, Dropdown, DropdownItem, DropdownOption, Frame, FrameTier, Icon, Modal,
    ModalBackdrop, ObjectBarButton, ObjectBarItem, ProgressBar, Row, SettingsTab, SnackbarKind,
    SurfaceKind, Text as UiText, TextInput, Theme,
};

use super::text_extract::extracted_text_transform;
use super::*;
use crate::ai::translate::{
    AUTO_LANGUAGE, TRANSLATE_LANGUAGES, is_auto_lang, source_language_label, target_language_label,
    translate_text,
};
use crate::tasks::{TaskId, TaskKind, TaskStart};

const TRANSLATE_MODAL_WIDTH: f32 = 440.0;
const TRANSLATE_COPY_GAP: f32 = 16.0;

enum TranslateWorkerMsg {
    Progress { done: usize, total: usize },
    Finished(Result<Vec<(ObjectId, String)>, String>),
}

struct TranslateJob {
    task_id: TaskId,
    target_ids: Vec<ObjectId>,
    target_lang: String,
    status: String,
    anim: f32,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<TranslateWorkerMsg>,
    outcome: Option<Result<Vec<(ObjectId, String)>, String>>,
}

#[derive(Default)]
pub(crate) struct TextTranslateState {
    pub(crate) modal_open: bool,
    custom_model_input: bool,
    jobs: Vec<TranslateJob>,
    pump: bool,
}

impl TextTranslateState {
    pub(crate) fn close_modal(&mut self) {
        self.modal_open = false;
        self.custom_model_input = false;
    }

    pub(crate) fn reset(&mut self) {
        self.close_modal();
        for job in self.jobs.drain(..) {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.pump = false;
    }

    pub(crate) fn is_busy_for(&self, id: ObjectId) -> bool {
        self.jobs.iter().any(|job| job.target_ids.contains(&id))
    }

    pub(crate) fn active_job_for(&self, id: ObjectId) -> Option<(TaskId, &str)> {
        self.jobs
            .iter()
            .find(|job| job.target_ids.contains(&id))
            .map(|job| (job.task_id, job.status.as_str()))
    }
}

enum Finish {
    Done,
    Retry(TranslateJob),
}

fn swap_languages(source: &str, target: &str) -> Option<(String, String)> {
    if is_auto_lang(source) {
        return None;
    }
    Some((target.to_string(), source.to_string()))
}

fn build_translated_copy(source: &Text, translated: &str) -> Text {
    let mut copy = source.clone();
    copy.spans.clear();
    let lines = if translated.is_empty() {
        1
    } else {
        translated.split('\n').count().max(1)
    };
    copy.height = Text::height_for_lines(lines, copy.line_height, copy.padding).max(36.0);
    copy.set_content(translated);
    copy
}

fn language_option(code: &'static str, name: &'static str, native: &'static str) -> DropdownOption {
    let mut opt = DropdownOption::new(code, name).trailing(code.to_ascii_uppercase());
    if native != name {
        opt = opt.description(native);
    }
    opt
}

fn source_language_items() -> Vec<DropdownItem> {
    let mut items = Vec::with_capacity(TRANSLATE_LANGUAGES.len() + 2);
    items.push(DropdownItem::Option(
        DropdownOption::new(AUTO_LANGUAGE.code, AUTO_LANGUAGE.name)
            .icon("sparkles")
            .description(AUTO_LANGUAGE.native),
    ));
    items.push(DropdownItem::separator());
    for lang in TRANSLATE_LANGUAGES {
        items.push(DropdownItem::Option(language_option(
            lang.code,
            lang.name,
            lang.native,
        )));
    }
    items
}

fn target_language_items() -> Vec<DropdownItem> {
    TRANSLATE_LANGUAGES
        .iter()
        .map(|lang| DropdownItem::Option(language_option(lang.code, lang.name, lang.native)))
        .collect()
}

fn model_items(
    available_models: &[String],
    main_model: &str,
    override_model: &str,
) -> Vec<DropdownItem> {
    let main_desc: SharedString = if main_model.trim().is_empty() {
        "Not configured in Settings".into()
    } else {
        main_model.trim().to_string().into()
    };

    let mut items = vec![DropdownItem::Option(
        DropdownOption::new("", "Main model")
            .icon("sparkles")
            .description(main_desc),
    )];

    let mut models: Vec<String> = available_models.to_vec();
    let override_trimmed = override_model.trim();
    if !override_trimmed.is_empty() && !models.iter().any(|m| m == override_trimmed) {
        models.insert(0, override_trimmed.to_string());
    }

    if !models.is_empty() {
        items.push(DropdownItem::separator());
        items.push(DropdownItem::group("Available Models"));
        for model in models {
            let mut opt = DropdownOption::new(model.clone(), model.clone());
            if model == main_model.trim() {
                opt = opt.trailing("Main");
            }
            items.push(DropdownItem::Option(opt));
        }
    }

    items
}

impl Editor {
    pub(crate) fn selected_translatable_text_ids(&self) -> Vec<ObjectId> {
        if let Some(ids) = self.uniform_selected_ids(|payload| matches!(payload, Payload::Text(_)))
        {
            return ids
                .into_iter()
                .filter(|&id| {
                    matches!(
                        self.session.document().object_payload(id),
                        Some(Payload::Text(text)) if !text.content.trim().is_empty()
                    )
                })
                .collect();
        }
        let Some(id) = self.session.context().selection().active() else {
            return Vec::new();
        };
        if matches!(
            self.session.document().object_payload(id),
            Some(Payload::Text(text)) if !text.content.trim().is_empty()
        ) {
            vec![id]
        } else {
            Vec::new()
        }
    }

    pub(crate) fn open_text_translate_modal(&mut self, cx: &mut Context<Self>) {
        self.close_transient_popovers();
        self.menu = None;
        self.text_translate.modal_open = true;
        self.maybe_auto_probe_ai_provider(cx);
        cx.notify();
    }

    pub(crate) fn close_text_translate_modal(&mut self, cx: &mut Context<Self>) {
        if self.text_translate.modal_open || self.text_translate.custom_model_input {
            self.text_translate.close_modal();
            cx.notify();
        }
    }

    pub(crate) fn cancel_text_translation_task(&mut self, task_id: TaskId) {
        self.text_translate.jobs.retain(|job| {
            if job.task_id == task_id {
                job.cancel_flag.store(true, Ordering::Relaxed);
                false
            } else {
                true
            }
        });
    }

    pub(crate) fn text_translate_item(
        &self,
        active_id: ObjectId,
        cx: &mut Context<Self>,
    ) -> ObjectBarButton {
        let view = cx.entity();
        let busy = self.text_translate.is_busy_for(active_id);
        ObjectBarItem::icon_button("text-translate", "language")
            .selected(self.text_translate.modal_open || busy)
            .tooltip(if busy {
                "Translating…"
            } else {
                "Translate with AI"
            })
            .tooltip_description("Translate text into a new Text object below")
            .on_click(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.open_text_translate_modal(cx);
                });
            })
    }

    pub(super) fn text_translate_modal_overlay(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.text_translate.modal_open {
            return None;
        }

        let view = cx.entity();
        let source_lang = self.ai.config.translate.source_lang.clone();
        let target_lang = self.ai.config.translate.target_lang.clone();
        let provider_label = self.ai.active_provider_label();
        let main_model = self.ai.config.model.trim().to_string();
        let override_model = self.ai.config.translate_model_override().to_string();
        let effective_model = self.ai.config.effective_translate_model().to_string();
        let available_models = self.ai.available_models();
        let custom_model_input = self.text_translate.custom_model_input;
        let is_testing = self.ai.is_testing();

        let target_ids = self.selected_translatable_text_ids();
        let active_job = target_ids
            .iter()
            .find_map(|id| self.text_translate.active_job_for(*id))
            .map(|(task_id, status)| (task_id, status.to_string()));
        let can_translate =
            !effective_model.is_empty() && !target_ids.is_empty() && active_job.is_none();

        let source_dd = Dropdown::from_items(
            "text-translate-source",
            source_language_items(),
            Some(source_lang.clone().into()),
        )
        .fill_width()
        .searchable(true)
        .search_placeholder("Search language…")
        .on_select({
            let view = view.clone();
            move |code, _, cx| {
                view.update(cx, |this, cx| {
                    this.ai.config.translate.source_lang = code.to_string();
                    this.ai.config.save();
                    cx.notify();
                });
            }
        })
        .theme(theme.clone())
        .density(density);

        let swap_disabled = is_auto_lang(&source_lang);
        let swap_btn = Button::icon_square("arrows-exchange")
            .id("text-translate-swap")
            .disabled(swap_disabled)
            .tooltip(if swap_disabled {
                "Pick a source language to swap"
            } else {
                "Swap languages"
            })
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if let Some((next_src, next_dst)) = swap_languages(
                            &this.ai.config.translate.source_lang,
                            &this.ai.config.translate.target_lang,
                        ) {
                            this.ai.config.translate.source_lang = next_src;
                            this.ai.config.translate.target_lang = next_dst;
                            this.ai.config.save();
                            cx.notify();
                        }
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let target_dd = Dropdown::from_items(
            "text-translate-target",
            target_language_items(),
            Some(target_lang.clone().into()),
        )
        .fill_width()
        .searchable(true)
        .search_placeholder("Search language…")
        .on_select({
            let view = view.clone();
            move |code, _, cx| {
                view.update(cx, |this, cx| {
                    this.ai.config.translate.target_lang = code.to_string();
                    this.ai.config.save();
                    cx.notify();
                });
            }
        })
        .theme(theme.clone())
        .density(density);

        let lang_card = Frame::medium()
            .surface(SurfaceKind::Panel)
            .fill_width()
            .col()
            .theme(theme.clone())
            .density(density)
            .child(
                UiText::new("Languages")
                    .sm()
                    .medium()
                    .secondary()
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Row::new()
                    .fill()
                    .gap_small()
                    .align_center(true)
                    .theme(theme.clone())
                    .density(density)
                    .child(div().flex_1().min_w_0().child(source_dd))
                    .child(swap_btn)
                    .child(div().flex_1().min_w_0().child(target_dd)),
            );

        let mut model_label_row = Row::new()
            .gap_small()
            .align_center(true)
            .theme(theme.clone())
            .density(density)
            .child(
                UiText::new("Model")
                    .sm()
                    .medium()
                    .secondary()
                    .theme(theme.clone())
                    .density(density),
            );
        if is_testing {
            model_label_row = model_label_row.child(
                UiText::new("Checking…")
                    .xs()
                    .muted()
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let model_header = Row::new()
            .fill()
            .justify_between()
            .align_center(true)
            .theme(theme.clone())
            .density(density)
            .child(model_label_row)
            .child(
                Row::new()
                    .gap_small()
                    .align_center(true)
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Button::icon_square("pencil")
                            .id("text-translate-model-custom")
                            .small()
                            .ghost()
                            .selected(custom_model_input)
                            .tooltip("Type custom model ID")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.text_translate.custom_model_input =
                                            !this.text_translate.custom_model_input;
                                        cx.notify();
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        Button::icon_square("refresh")
                            .id("text-translate-model-refresh")
                            .small()
                            .ghost()
                            .disabled(is_testing)
                            .tooltip("Fetch models from server")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.start_ai_connection_test(cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    ),
            );

        let model_control = if custom_model_input {
            let placeholder = if main_model.is_empty() {
                "Model ID"
            } else {
                "Empty = main model"
            };
            TextInput::new("text-translate-model-input", override_model.clone())
                .mono(true)
                .icon("sparkles")
                .clearable(true)
                .placeholder(placeholder)
                .on_change({
                    let view = view.clone();
                    move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            this.ai.config.set_translate_model_override(&value);
                            this.ai.config.save();
                            cx.notify();
                        });
                    }
                })
                .theme(theme.clone())
                .density(density)
                .into_any_element()
        } else {
            Dropdown::from_items(
                "text-translate-model",
                model_items(&available_models, &main_model, &override_model),
                Some(override_model.clone().into()),
            )
            .fill_width()
            .searchable(true)
            .search_placeholder("Filter models…")
            .on_select({
                let view = view.clone();
                move |model, _, cx| {
                    view.update(cx, |this, cx| {
                        this.ai.config.set_translate_model_override(model.as_ref());
                        if !model.trim().is_empty() {
                            this.ai.config.remember_model(model.as_ref());
                        }
                        this.ai.config.save();
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density)
            .into_any_element()
        };

        let mut model_card = Frame::medium()
            .surface(SurfaceKind::Panel)
            .fill_width()
            .col()
            .theme(theme.clone())
            .density(density)
            .child(model_header)
            .child(model_control);

        if effective_model.is_empty() {
            model_card = model_card.child(
                UiText::new("No AI model configured")
                    .xs()
                    .color(theme.status.warning)
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(theme.frame.gap(FrameTier::Large)))
            .child(lang_card)
            .child(model_card);

        if target_ids.is_empty() {
            body = body.child(
                UiText::new("Selected text is empty")
                    .xs()
                    .color(theme.status.warning)
                    .theme(theme.clone())
                    .density(density),
            );
        }

        if let Some((_, ref job_status)) = active_job {
            body = body.child(
                Frame::medium()
                    .surface(SurfaceKind::Panel)
                    .fill_width()
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Icon::new("language")
                            .size(px(density.sizes().icon_small))
                            .color(theme.accent)
                            .theme(theme.clone()),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            UiText::new(job_status.clone())
                                .xs()
                                .secondary()
                                .truncate()
                                .theme(theme.clone())
                                .density(density),
                        ),
                    ),
            );
        }

        let settings_btn = Button::new("AI Settings")
            .id("text-translate-settings")
            .icon("settings")
            .tooltip("Open AI Providers in Settings")
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.close_text_translate_modal(cx);
                        this.themes.settings_tab = SettingsTab::Ai;
                        this.ai.models_plugins.active_section =
                            gpui_duckx::ModelsPluginsSection::Providers;
                        this.chrome.new_doc_modal_open = false;
                        this.chrome.open_doc_modal_open = false;
                        this.chrome.settings_open = true;
                        this.maybe_auto_probe_ai_provider(cx);
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let mut modal = Modal::new("Translate Text")
            .id("text-translate-modal")
            .icon("language")
            .subtitle(provider_label)
            .width(px(TRANSLATE_MODAL_WIDTH))
            .theme(theme.clone())
            .density(density)
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| this.close_text_translate_modal(cx));
                }
            })
            .child(body)
            .leading(settings_btn);

        if let Some((task_id, _)) = active_job {
            let close_btn = Button::new("Close")
                .id("text-translate-close")
                .theme(theme.clone())
                .density(density)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| this.close_text_translate_modal(cx));
                    }
                });
            let stop_btn = Button::new("Cancel Translation")
                .id("text-translate-stop")
                .icon("x")
                .danger(true)
                .theme(theme.clone())
                .density(density)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| this.cancel_task(task_id, cx));
                    }
                });
            modal = modal.action(close_btn).action(stop_btn);
        } else {
            let cancel_btn = Button::new("Cancel")
                .id("text-translate-cancel")
                .theme(theme.clone())
                .density(density)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| this.close_text_translate_modal(cx));
                    }
                });
            let confirm_btn = Button::new("Translate")
                .id("text-translate-confirm")
                .icon("sparkles")
                .primary()
                .disabled(!can_translate)
                .theme(theme.clone())
                .density(density)
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            this.start_text_translation(window, cx);
                        });
                    }
                });
            modal = modal.action(cancel_btn).action(confirm_btn);
        }

        Some(
            ModalBackdrop::new("text-translate-backdrop")
                .on_dismiss(move |_, cx| {
                    view.update(cx, |this, cx| this.close_text_translate_modal(cx));
                })
                .theme(theme.clone())
                .child(modal)
                .into_any_element(),
        )
    }

    pub(crate) fn start_text_translation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.inline_edit.target, Some(EditTarget::Text(_))) {
            self.finish_text_edit(window, cx);
        }

        let target_ids = self.selected_translatable_text_ids();
        if target_ids.is_empty() {
            self.show_toast(SnackbarKind::Warning, "Selected text is empty", cx);
            return;
        }
        if target_ids
            .iter()
            .any(|id| self.text_translate.is_busy_for(*id))
        {
            self.show_toast(
                SnackbarKind::Warning,
                "Translation already in progress for selected text",
                cx,
            );
            return;
        }

        let model_override = {
            let m = self.ai.config.translate_model_override().trim();
            (!m.is_empty()).then(|| m.to_string())
        };
        let effective_model = self
            .ai
            .config
            .effective_translate_model()
            .trim()
            .to_string();
        if effective_model.is_empty() {
            self.show_toast(
                SnackbarKind::Warning,
                "No AI model selected in Settings → AI Providers",
                cx,
            );
            return;
        }

        if let Some(ref override_name) = model_override {
            self.ai.config.remember_model(override_name);
            self.ai.config.save();
        }

        let mut items = Vec::with_capacity(target_ids.len());
        for &id in &target_ids {
            if let Some(Payload::Text(text)) = self.session.document().object_payload(id) {
                items.push((id, text.content.to_string()));
            }
        }
        if items.is_empty() {
            return;
        }

        let source_lang = self.ai.config.translate.source_lang.clone();
        let target_lang = self.ai.config.translate.target_lang.clone();
        let target_label = target_language_label(&target_lang);
        let source_label = source_language_label(&source_lang);
        let total = items.len();
        let status = if total == 1 {
            format!("Translating to {target_label}…")
        } else {
            format!("Translating {total} items to {target_label}…")
        };
        let title = if is_auto_lang(&source_lang) {
            format!("Translate → {target_label}")
        } else {
            format!("Translate {source_label} → {target_label}")
        };
        let detail = Some(if total == 1 {
            effective_model.clone()
        } else {
            format!("0 / {total} · {effective_model}")
        });

        self.text_translate.close_modal();

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (task_id, cancel_flag) = self.tasks.start_with_icon(
            TaskStart {
                kind: TaskKind::AiRequest,
                icon: "language",
                title,
                detail,
                progress: (total > 1).then_some(0.0),
                cancellable: true,
            },
            cancel_flag,
        );

        let config = self.ai.config.clone();
        let worker_cancel = Arc::clone(&cancel_flag);
        let worker_target = target_lang.clone();
        let worker_source = source_lang;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut results = Vec::with_capacity(items.len());
            for (index, (id, content)) in items.into_iter().enumerate() {
                if worker_cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(TranslateWorkerMsg::Finished(Err("Cancelled".to_string())));
                    return;
                }
                match translate_text(
                    &config,
                    &worker_source,
                    &worker_target,
                    &content,
                    model_override.as_deref(),
                    Some(&worker_cancel),
                ) {
                    Ok(translated) => {
                        results.push((id, translated));
                        if total > 1 {
                            let _ = tx.send(TranslateWorkerMsg::Progress {
                                done: index + 1,
                                total,
                            });
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(TranslateWorkerMsg::Finished(Err(err)));
                        return;
                    }
                }
            }
            let _ = tx.send(TranslateWorkerMsg::Finished(Ok(results)));
        });

        self.text_translate.jobs.push(TranslateJob {
            task_id,
            target_ids,
            target_lang,
            status,
            anim: 0.0,
            cancel_flag,
            receiver: rx,
            outcome: None,
        });
        self.ensure_text_translate_pump(window, cx);
        self.request_task_pump(cx);
        cx.notify();
    }

    fn ensure_text_translate_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text_translate.pump {
            return;
        }
        self.text_translate.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let stop = this
                    .update(async_cx, |this, cx| {
                        this.poll_text_translations(cx);
                        if this.text_translate.jobs.is_empty() {
                            this.text_translate.pump = false;
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(true);
                if stop {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_text_translations(&mut self, cx: &mut Context<Self>) {
        for job in &mut self.text_translate.jobs {
            job.anim = (job.anim + 0.08) % 1.0;
            if job.outcome.is_some() {
                continue;
            }
            loop {
                match job.receiver.try_recv() {
                    Ok(TranslateWorkerMsg::Progress { done, total }) => {
                        let pct = (done as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                        let target_label = target_language_label(&job.target_lang);
                        job.status = format!("Translating ({done}/{total}) to {target_label}…");
                        self.tasks.update_progress(
                            job.task_id,
                            Some(pct),
                            Some(format!("{done} / {total}")),
                        );
                    }
                    Ok(TranslateWorkerMsg::Finished(result)) => {
                        job.outcome = Some(result);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        job.outcome = Some(Err("Translation channel closed".to_string()));
                        break;
                    }
                }
            }
        }

        let mut pending = Vec::new();
        let mut rest = Vec::new();
        for job in self.text_translate.jobs.drain(..) {
            if job.outcome.is_some() {
                pending.push(job);
            } else {
                rest.push(job);
            }
        }
        self.text_translate.jobs = rest;

        let mut retry = Vec::new();
        for job in pending {
            match self.finish_text_translation(job, cx) {
                Finish::Done => {}
                Finish::Retry(job) => retry.push(job),
            }
        }
        self.text_translate.jobs.extend(retry);
        cx.notify();
    }

    fn finish_text_translation(&mut self, job: TranslateJob, cx: &mut Context<Self>) -> Finish {
        if job.cancel_flag.load(Ordering::Relaxed) {
            return Finish::Done;
        }
        if self.session.active_modal().is_some() {
            return Finish::Retry(job);
        }
        let Some(ref result) = job.outcome else {
            return Finish::Done;
        };

        let results = match result {
            Ok(results) => results.clone(),
            Err(err) => {
                if err == "Cancelled" {
                    self.tasks.mark_cancelled(job.task_id, None);
                } else {
                    self.tasks.fail(job.task_id, err.clone());
                    self.show_toast(
                        SnackbarKind::Error,
                        format!("Translation failed: {err}"),
                        cx,
                    );
                }
                return Finish::Done;
            }
        };

        let target_label = target_language_label(&job.target_lang);
        let mut add_items = Vec::with_capacity(results.len());
        for (id, translated) in &results {
            let Some(object) = self.session.document().object(*id) else {
                continue;
            };
            let Some(Payload::Text(source)) = self.session.document().object_payload(*id) else {
                continue;
            };
            let copy = build_translated_copy(&source, translated);
            let source_size = Vec2::new(source.width, source.height);
            let copy_size = Vec2::new(copy.width, copy.height);
            let transform = extracted_text_transform(
                object.transform(),
                source_size,
                copy_size,
                TRANSLATE_COPY_GAP,
            );
            let base_name = object.name().trim();
            let name = if base_name.is_empty() {
                format!("Translated ({target_label})")
            } else {
                format!("{base_name} ({target_label})")
            };
            add_items.push(AddObject {
                name,
                object: NewObject::Text(copy),
                transform,
                parent: object.parent(),
            });
        }

        if add_items.is_empty() {
            self.tasks
                .complete(job.task_id, Some("No matching text objects".to_string()));
            return Finish::Done;
        }

        let count = add_items.len();
        let outcome = if count == 1 {
            match self.session.exec(add_items.into_iter().next().unwrap()) {
                OpResult::Done(_) => Ok(()),
                OpResult::Rejected(OpReject::ModalBusy) => Err(true),
                OpResult::Rejected(_) => Err(false),
            }
        } else {
            match self.session.exec(AddObjectsBatch { items: add_items }) {
                OpResult::Done(_) => Ok(()),
                OpResult::Rejected(OpReject::ModalBusy) => Err(true),
                OpResult::Rejected(_) => Err(false),
            }
        };

        match outcome {
            Ok(()) => {
                self.session.set_mode(EditorMode::Object);
                self.session.set_tool(ToolKind::Select);
                let msg = if count == 1 {
                    format!("Translated text placed below ({target_label})")
                } else {
                    format!("Placed {count} translated texts below ({target_label})")
                };
                self.tasks.complete(job.task_id, Some(msg.clone()));
                self.show_toast(SnackbarKind::Info, msg, cx);
                Finish::Done
            }
            Err(true) => Finish::Retry(job),
            Err(false) => {
                let err = "Could not create translated text";
                self.tasks.fail(job.task_id, err);
                self.show_toast(
                    SnackbarKind::Error,
                    format!("Translation failed: {err}"),
                    cx,
                );
                Finish::Done
            }
        }
    }

    pub(super) fn text_translate_progress_overlay(
        &self,
        theme: &Theme,
        density: Density,
    ) -> Option<AnyElement> {
        if self.text_translate.jobs.is_empty() {
            return None;
        }
        let viewport = self.session.context().viewport();
        let gap = theme.frame.gap(FrameTier::Medium);
        let mut layer = div().absolute().inset_0();
        let mut any = false;
        for job in &self.text_translate.jobs {
            for &id in &job.target_ids {
                let Some(aabb) = self.session.document().world_aabb(id) else {
                    continue;
                };
                any = true;
                let min = viewport.world_to_screen(aabb.min);
                let max = viewport.world_to_screen(aabb.max);
                let left = min.x.min(max.x);
                let bottom = min.y.max(max.y);
                let width = (max.x - min.x).abs().max(140.0);
                layer = layer.child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(bottom + gap))
                        .w(px(width))
                        .child(
                            Frame::small()
                                .transparent()
                                .col()
                                .theme(theme.clone())
                                .density(density)
                                .child(
                                    ProgressBar::indeterminate(job.anim)
                                        .width(px(width))
                                        .theme(theme.clone())
                                        .density(density),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(gap))
                                        .child(
                                            Icon::new("language")
                                                .size(px(density.sizes().icon_small))
                                                .color(theme.accent)
                                                .theme(theme.clone()),
                                        )
                                        .child(
                                            UiText::new(job.status.clone())
                                                .xs()
                                                .secondary()
                                                .theme(theme.clone())
                                                .density(density),
                                        ),
                                ),
                        ),
                );
            }
        }
        if !any {
            return None;
        }
        Some(layer.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{build_translated_copy, swap_languages};
    use crate::ai::translate::AUTO_LANG_CODE;
    use duckx_core::{Rgba, Text, TextAlign, TextSpan};

    #[test]
    fn swap_languages_blocks_auto_and_swaps_explicit_pair() {
        assert_eq!(swap_languages(AUTO_LANG_CODE, "th"), None);
        assert_eq!(
            swap_languages("en", "th"),
            Some(("th".to_string(), "en".to_string()))
        );
    }

    #[test]
    fn build_translated_copy_preserves_style_clears_spans_and_grows_height() {
        let mut source = Text::new("Hello");
        source.width = 240.0;
        source.font_size = 20.0;
        source.line_height = 28.0;
        source.padding = 6.0;
        source.align = TextAlign::Center;
        source.color = Rgba::new(0.1, 0.2, 0.3, 1.0);
        source.spans.push(TextSpan {
            start: 0,
            end: 5,
            color: Some(Rgba::BLACK),
            weight: Some(700.0),
            italic: None,
            strikethrough: None,
        });

        let copy = build_translated_copy(&source, "บรรทัด 1\nบรรทัด 2\nบรรทัด 3");
        assert_eq!(copy.content.as_ref(), "บรรทัด 1\nบรรทัด 2\nบรรทัด 3");
        assert!(copy.spans.is_empty());
        assert_eq!(copy.width, 240.0);
        assert_eq!(copy.align, TextAlign::Center);
        assert_eq!(copy.color, source.color);
        assert!(copy.height > source.height);
    }
}
