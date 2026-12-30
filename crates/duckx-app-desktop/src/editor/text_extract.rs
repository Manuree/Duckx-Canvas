//! Extract Text (OCR) for image objects.
//!
//! Supports switchable backends configured via [`crate::ai::ModelTarget`]:
//! - Built-in local `openthaiv2` (OpenThai 2.2 OCR Text, Thai + English, Apache-2.0)
//! - Built-in local `ppocrv6` (PP-OCRv6 Tiny, 50 languages, Apache-2.0)
//! - Built-in local `ocrs` / `rten` (legacy English/Latin, cached under `models/ocr/ocrs/`)
//! - Vision LLM via any configured AI provider (`Bionic LMStudio`, `Ollama`,
//!   `OpenAI-compatible`, `OpenRouter`, `Google Gemini`, or custom named providers)
//!
//! Execution runs on a background thread tracked by [`TaskManager`]
//! (`TaskKind::AiRequest`) with cancellation support and on-canvas progress.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use duckx_services::ocr::{NativeOcrEngine, OcrOptions, OcrOutcome, run_ocr_with_options};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, div, px,
};
use gpui_duckx::{
    Button, Density, Dropdown, DropdownItem, DropdownOption, Frame, FrameTier, Icon, Modal,
    ModalBackdrop, ProgressBar, Row, SettingsTab, SnackbarKind, SurfaceKind, Text as UiText,
    TextInput, Theme,
};

use super::*;
use crate::ai::{self, AiProviderKind, ModelTarget, OcrOutputMode};
use crate::tasks::{TaskId, TaskKind, TaskStart};

const EXTRACT_MODAL_WIDTH: f32 = 440.0;
const EXTRACT_GAP: f32 = 16.0;
const ENGINE_AI_VISION: &str = "ai";

fn native_engine_key(engine: NativeOcrEngine) -> String {
    format!("native:{}", engine.id())
}

struct ExtractJob {
    task_id: TaskId,
    id: ObjectId,
    status: String,
    anim: f32,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<OcrOutcome, String>>,
    outcome: Option<Result<OcrOutcome, String>>,
}

#[derive(Default)]
pub(super) struct TextExtractRuntime {
    pub(crate) modal_target: Option<ObjectId>,
    custom_model_input: bool,
    probed_provider_key: Option<String>,
    probed_models: Vec<String>,
    probing: bool,
    probe_generation: u64,
    jobs: Vec<ExtractJob>,
    pump: bool,
}

impl TextExtractRuntime {
    pub(crate) fn close_modal(&mut self) {
        self.modal_target = None;
        self.custom_model_input = false;
    }

    pub(crate) fn reset(&mut self) {
        self.close_modal();
        self.clear_probe();
        for job in self.jobs.drain(..) {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.pump = false;
    }

    fn clear_probe(&mut self) {
        self.probe_generation = self.probe_generation.wrapping_add(1);
        self.probing = false;
        self.probed_provider_key = None;
        self.probed_models.clear();
    }

    pub(crate) fn active_job_for(&self, id: ObjectId) -> Option<(TaskId, &str)> {
        self.jobs
            .iter()
            .find(|job| job.id == id)
            .map(|job| (job.task_id, job.status.as_str()))
    }
}

/// Width and height for a text box that fits `content` at the given metrics.
pub(super) fn text_frame_size(
    content: &str,
    font_size: f32,
    line_height: f32,
    padding: f32,
) -> (f32, f32) {
    let longest = content
        .split('\n')
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(4)
        .max(4);
    let char_w = (font_size * 0.55).max(8.0);
    let width = (longest as f32 * char_w + padding.max(0.0) * 2.0).clamp(80.0, 720.0);
    let lines = if content.is_empty() {
        1
    } else {
        content.split('\n').count().max(1)
    };
    let height = Text::height_for_lines(lines, line_height, padding).max(36.0);
    (width, height)
}

/// Places an axis-aligned text box just below the source image's world bounds.
pub(super) fn extracted_text_transform(
    source: Transform2D,
    source_size: Vec2,
    text_size: Vec2,
    gap: f32,
) -> Transform2D {
    let source_aabb = source.world_aabb(source_size);
    let mut next = Transform2D::IDENTITY;
    let aabb = next.world_aabb(text_size);
    next.translation = Vec2::new(
        source_aabb.min.x - aabb.min.x,
        source_aabb.max.y + gap - aabb.min.y,
    );
    next
}

fn engine_items() -> Vec<DropdownItem> {
    let mut items = Vec::with_capacity(NativeOcrEngine::ALL.len() + 1);
    for engine in NativeOcrEngine::ALL {
        let state = if engine.is_bundled() {
            "Bundled offline"
        } else if engine.is_ready() {
            "Cached locally"
        } else {
            match engine {
                NativeOcrEngine::OpenThaiV2 => "Downloads ~6 MB on first run",
                NativeOcrEngine::PpOcrV6 => "Downloads ~6 MB on first run",
                NativeOcrEngine::Ocrs => "Downloads weights on first run",
            }
        };
        items.push(DropdownItem::Option(
            DropdownOption::new(native_engine_key(engine), engine.label())
                .icon("cpu")
                .description(format!("{} · {state}", engine.description()))
                .trailing(engine.trailing()),
        ));
    }
    items.push(DropdownItem::Option(
        DropdownOption::new(ENGINE_AI_VISION, "AI Vision Model")
            .icon("sparkles")
            .description("Tables, handwriting & layout via AI provider")
            .trailing("VLM"),
    ));
    items
}

fn ocr_provider_items(config: &ai::AiConfig, active_label: &str) -> Vec<DropdownItem> {
    let mut items = vec![
        DropdownItem::Option(
            DropdownOption::new("", "Active provider")
                .icon("sparkles")
                .description(active_label.to_string()),
        ),
        DropdownItem::separator(),
        DropdownItem::group("Built-in Providers"),
    ];
    for kind in AiProviderKind::ALL {
        let mut opt = DropdownOption::new(format!("builtin:{}", kind.as_str()), kind.label())
            .description(kind.description());
        if kind.is_local() {
            opt = opt.trailing("Local");
        }
        items.push(DropdownItem::Option(opt));
    }
    if !config.named.is_empty() {
        items.push(DropdownItem::separator());
        items.push(DropdownItem::group("Custom Providers"));
        for entry in &config.named {
            let opt = DropdownOption::new(format!("named:{}", entry.name), entry.name.clone())
                .description(format!("Custom · {}", entry.kind.label()));
            items.push(DropdownItem::Option(opt));
        }
    }
    items
}

fn ocr_model_items(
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
        DropdownOption::new("", "Provider main model")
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

fn output_mode_items() -> Vec<DropdownItem> {
    OcrOutputMode::ALL
        .iter()
        .map(|mode| DropdownItem::Option(DropdownOption::new(mode.as_str(), mode.label())))
        .collect()
}

enum Finish {
    Done,
    Retry(ExtractJob),
}

impl Editor {
    pub(crate) fn cancel_text_extractions(&mut self) {
        self.text_extract.reset();
    }

    pub(crate) fn cancel_text_extraction_task(&mut self, task_id: TaskId) {
        self.text_extract.jobs.retain(|job| {
            if job.task_id == task_id {
                job.cancel_flag.store(true, Ordering::Relaxed);
                false
            } else {
                true
            }
        });
    }

    pub(crate) fn text_extract_busy(&self, id: ObjectId) -> bool {
        self.text_extract.jobs.iter().any(|job| job.id == id)
    }

    pub(crate) fn text_extract_modal_open_for(&self, id: ObjectId) -> bool {
        self.text_extract.modal_target == Some(id)
    }

    pub(crate) fn text_extract_engine_summary(&self) -> String {
        match self.ai.config.ocr_target() {
            ModelTarget::Native { engine, .. } => {
                let parsed = NativeOcrEngine::parse(&engine).unwrap_or(NativeOcrEngine::OpenThaiV2);
                format!("Local ({})", parsed.short_label())
            }
            ModelTarget::Provider { provider_id, model } => {
                let resolved = self
                    .ai
                    .config
                    .resolve_provider(provider_id.as_deref())
                    .unwrap_or_else(|_| self.ai.config.clone());
                let eff_model = model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| resolved.model.trim());
                let prov_label = self.ai.config.provider_label_for(provider_id.as_deref());
                if eff_model.is_empty() {
                    format!("AI · {prov_label}")
                } else {
                    format!("AI · {eff_model}")
                }
            }
            ModelTarget::LocalFile { category, path } => format!("File · {category}/{path}"),
            ModelTarget::WorkflowPreset { preset_id } => format!("Preset · {preset_id}"),
        }
    }

    pub(crate) fn open_text_extract_modal(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        if !matches!(
            self.session.document().object_payload(id),
            Some(Payload::Image(_))
        ) {
            return;
        }
        self.close_transient_popovers();
        self.menu = None;
        self.text_extract.modal_target = Some(id);
        self.maybe_probe_ocr_provider(cx);
        cx.notify();
    }

    pub(crate) fn close_text_extract_modal(&mut self, cx: &mut Context<Self>) {
        if self.text_extract.modal_target.is_some() || self.text_extract.custom_model_input {
            self.text_extract.close_modal();
            cx.notify();
        }
    }

    fn ocr_available_models(&self, provider_id: Option<&str>) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        let mut push = |m: &str| {
            let trimmed = m.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                out.push(trimmed.to_string());
            }
        };

        let targeting_active = provider_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .is_none_or(|id| id == self.ai.config.active_provider_id());

        if targeting_active {
            for m in self.ai.available_models() {
                push(&m);
            }
        } else {
            for m in &self.text_extract.probed_models {
                push(m);
            }
            for m in self.ai.config.recent_models_for(provider_id) {
                push(&m);
            }
        }
        out
    }

    fn maybe_probe_ocr_provider(&mut self, cx: &mut Context<Self>) {
        let ModelTarget::Provider { provider_id, .. } = self.ai.config.ocr_target() else {
            return;
        };
        let targeting_active = provider_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .is_none_or(|id| id == self.ai.config.active_provider_id());
        if targeting_active {
            self.maybe_auto_probe_ai_provider(cx);
            return;
        }
        let Ok(resolved) = self.ai.config.resolve_provider(provider_id.as_deref()) else {
            return;
        };
        let key = format!("{} {}", resolved.active_provider_id(), resolved.endpoint());
        if self.text_extract.probing
            || self.text_extract.probed_provider_key.as_deref() == Some(key.as_str())
        {
            return;
        }
        self.start_ocr_provider_probe(resolved, key, cx);
    }

    fn refresh_ocr_provider_models(&mut self, cx: &mut Context<Self>) {
        let ModelTarget::Provider { provider_id, .. } = self.ai.config.ocr_target() else {
            return;
        };
        let targeting_active = provider_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .is_none_or(|id| id == self.ai.config.active_provider_id());
        if targeting_active {
            self.start_ai_connection_test(cx);
            return;
        }
        if let Ok(resolved) = self.ai.config.resolve_provider(provider_id.as_deref()) {
            let key = format!("{} {}", resolved.active_provider_id(), resolved.endpoint());
            self.start_ocr_provider_probe(resolved, key, cx);
        }
    }

    fn start_ocr_provider_probe(
        &mut self,
        cfg: ai::AiConfig,
        key: String,
        cx: &mut Context<Self>,
    ) {
        self.text_extract.probe_generation = self.text_extract.probe_generation.wrapping_add(1);
        let generation = self.text_extract.probe_generation;
        self.text_extract.probing = true;
        self.text_extract.probed_provider_key = Some(key);

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { ai::list_models(&cfg) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.text_extract.probe_generation != generation {
                    return;
                }
                this.text_extract.probing = false;
                match result {
                    Ok(models) => {
                        this.text_extract.probed_models = models;
                    }
                    Err(_) => {
                        this.text_extract.probed_models.clear();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn text_extract_modal_overlay(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let target_id = self.text_extract.modal_target?;
        if !matches!(
            self.session.document().object_payload(target_id),
            Some(Payload::Image(_))
        ) {
            return None;
        }

        let view = cx.entity();
        let target = self.ai.config.ocr_target();
        let is_ai = matches!(target, ModelTarget::Provider { .. });
        let selected_native = match &target {
            ModelTarget::Native { engine, .. } => {
                NativeOcrEngine::parse(engine).unwrap_or(NativeOcrEngine::OpenThaiV2)
            }
            _ => NativeOcrEngine::OpenThaiV2,
        };
        let selected_engine = if is_ai {
            ENGINE_AI_VISION.to_string()
        } else {
            native_engine_key(selected_native)
        };
        let local_bundled = selected_native.is_bundled();
        let local_ready = selected_native.is_ready();

        let (selected_provider_id, selected_model_override) = match &target {
            ModelTarget::Provider { provider_id, model } => (
                provider_id.clone().unwrap_or_default(),
                model.clone().unwrap_or_default(),
            ),
            _ => (String::new(), String::new()),
        };

        let resolved_provider = self
            .ai
            .config
            .resolve_provider(
                (!selected_provider_id.is_empty()).then_some(selected_provider_id.as_str()),
            )
            .unwrap_or_else(|_| self.ai.config.clone());
        let main_model = resolved_provider.model.trim().to_string();
        let effective_model = if !selected_model_override.trim().is_empty() {
            selected_model_override.trim().to_string()
        } else {
            main_model.clone()
        };
        let active_provider_label = self.ai.active_provider_label();
        let selected_provider_label = self.ai.config.provider_label_for(
            (!selected_provider_id.is_empty()).then_some(selected_provider_id.as_str()),
        );
        let subtitle = if is_ai {
            format!("AI Vision · {selected_provider_label}")
        } else {
            format!("Built-in Local · {}", selected_native.short_label())
        };

        let active_job = self
            .text_extract
            .active_job_for(target_id)
            .map(|(task_id, status)| (task_id, status.to_string()));
        let can_extract = active_job.is_none() && (!is_ai || !effective_model.is_empty());

        let engine_dd = Dropdown::from_items(
            "text-extract-engine",
            engine_items(),
            Some(selected_engine.into()),
        )
        .fill_width()
        .on_select({
            let view = view.clone();
            move |engine, _, cx| {
                view.update(cx, |this, cx| {
                    if engine.as_ref() == ENGINE_AI_VISION {
                        if !matches!(this.ai.config.ocr_target(), ModelTarget::Provider { .. }) {
                            this.ai
                                .config
                                .set_ocr_target(ModelTarget::provider(None, None));
                            this.ai.config.save();
                        }
                        this.maybe_probe_ocr_provider(cx);
                    } else if let Some(native_id) = engine.as_ref().strip_prefix("native:") {
                        let parsed = NativeOcrEngine::parse(native_id)
                            .unwrap_or(NativeOcrEngine::OpenThaiV2);
                        this.ai
                            .config
                            .set_ocr_target(ModelTarget::native(parsed.id()));
                        this.ai.config.save();
                        this.text_extract.custom_model_input = false;
                    } else {
                        this.ai
                            .config
                            .set_ocr_target(ModelTarget::native_default_ocr());
                        this.ai.config.save();
                        this.text_extract.custom_model_input = false;
                    }
                    cx.notify();
                });
            }
        })
        .theme(theme.clone())
        .density(density);

        let engine_card = Frame::medium()
            .surface(SurfaceKind::Panel)
            .fill_width()
            .col()
            .theme(theme.clone())
            .density(density)
            .child(
                UiText::new("OCR Engine")
                    .sm()
                    .medium()
                    .secondary()
                    .theme(theme.clone())
                    .density(density),
            )
            .child(engine_dd);

        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(theme.frame.gap(FrameTier::Large)))
            .child(engine_card);

        if is_ai {
            let provider_dd = Dropdown::from_items(
                "text-extract-provider",
                ocr_provider_items(&self.ai.config, &active_provider_label),
                Some(selected_provider_id.clone().into()),
            )
            .fill_width()
            .on_select({
                let view = view.clone();
                move |pid, _, cx| {
                    view.update(cx, |this, cx| {
                        let next_pid = (!pid.trim().is_empty()).then(|| pid.to_string());
                        this.ai
                            .config
                            .set_ocr_target(ModelTarget::provider(next_pid, None));
                        this.ai.config.save();
                        this.text_extract.clear_probe();
                        this.maybe_probe_ocr_provider(cx);
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

            let targeting_active = selected_provider_id.is_empty()
                || selected_provider_id == self.ai.config.active_provider_id();
            let is_probing = if targeting_active {
                self.ai.is_testing()
            } else {
                self.text_extract.probing
            };
            let available_models = self.ocr_available_models(
                (!selected_provider_id.is_empty()).then_some(selected_provider_id.as_str()),
            );
            let custom_model_input = self.text_extract.custom_model_input;

            let mut model_label_row = Row::new()
                .gap_small()
                .align_center(true)
                .theme(theme.clone())
                .density(density)
                .child(
                    UiText::new("Vision Model")
                        .sm()
                        .medium()
                        .secondary()
                        .theme(theme.clone())
                        .density(density),
                );
            if is_probing {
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
                                .id("text-extract-model-custom")
                                .small()
                                .ghost()
                                .selected(custom_model_input)
                                .tooltip("Type custom model ID")
                                .on_click({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.text_extract.custom_model_input =
                                                !this.text_extract.custom_model_input;
                                            cx.notify();
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(
                            Button::icon_square("refresh")
                                .id("text-extract-model-refresh")
                                .small()
                                .ghost()
                                .disabled(is_probing)
                                .tooltip("Fetch models from server")
                                .on_click({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.refresh_ocr_provider_models(cx);
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                        ),
                );

            let provider_id_for_model = selected_provider_id.clone();
            let model_control = if custom_model_input {
                let placeholder = if main_model.is_empty() {
                    "Vision model ID (e.g. qwen2.5vl:7b)"
                } else {
                    "Empty = provider main model"
                };
                TextInput::new(
                    "text-extract-model-input",
                    selected_model_override.clone(),
                )
                .mono(true)
                .icon("sparkles")
                .clearable(true)
                .placeholder(placeholder)
                .on_change({
                    let view = view.clone();
                    let pid = provider_id_for_model;
                    move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            let next_pid = (!pid.trim().is_empty()).then(|| pid.clone());
                            let next_model = (!value.trim().is_empty()).then_some(value);
                            this.ai
                                .config
                                .set_ocr_target(ModelTarget::provider(next_pid, next_model));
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
                    "text-extract-model",
                    ocr_model_items(&available_models, &main_model, &selected_model_override),
                    Some(selected_model_override.clone().into()),
                )
                .fill_width()
                .searchable(true)
                .search_placeholder("Filter models…")
                .on_select({
                    let view = view.clone();
                    let pid = provider_id_for_model;
                    move |model, _, cx| {
                        view.update(cx, |this, cx| {
                            let next_pid = (!pid.trim().is_empty()).then(|| pid.clone());
                            let next_model =
                                (!model.trim().is_empty()).then(|| model.to_string());
                            if let Some(ref m) = next_model {
                                this.ai.config.remember_model_for(next_pid.as_deref(), m);
                            }
                            this.ai
                                .config
                                .set_ocr_target(ModelTarget::provider(next_pid, next_model));
                            this.ai.config.save();
                            cx.notify();
                        });
                    }
                })
                .theme(theme.clone())
                .density(density)
                .into_any_element()
            };

            let output_mode = self.ai.config.ocr.output_mode;
            let output_dd = Dropdown::from_items(
                "text-extract-output-mode",
                output_mode_items(),
                Some(output_mode.as_str().into()),
            )
            .fill_width()
            .on_select({
                let view = view.clone();
                move |mode_str, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(mode) = OcrOutputMode::parse(mode_str.as_ref()) {
                            this.ai.config.ocr.output_mode = mode;
                            this.ai.config.save();
                            cx.notify();
                        }
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

            let mut ai_card = Frame::medium()
                .surface(SurfaceKind::Panel)
                .fill_width()
                .col()
                .theme(theme.clone())
                .density(density)
                .child(
                    UiText::new("Provider")
                        .sm()
                        .medium()
                        .secondary()
                        .theme(theme.clone())
                        .density(density),
                )
                .child(provider_dd)
                .child(model_header)
                .child(model_control);

            if effective_model.is_empty() {
                ai_card = ai_card.child(
                    UiText::new("No AI model configured for this provider")
                        .xs()
                        .color(theme.status.warning)
                        .theme(theme.clone())
                        .density(density),
                );
            }

            let format_card = Frame::medium()
                .surface(SurfaceKind::Panel)
                .fill_width()
                .col()
                .theme(theme.clone())
                .density(density)
                .child(
                    UiText::new("Output Format")
                        .sm()
                        .medium()
                        .secondary()
                        .theme(theme.clone())
                        .density(density),
                )
                .child(output_dd);

            body = body.child(ai_card).child(format_card);
        } else {
            let status_text = if local_bundled {
                format!(
                    "{} weights are bundled and ready to run offline.",
                    selected_native.short_label()
                )
            } else if local_ready {
                format!(
                    "{} weights are cached locally and ready to run offline.",
                    selected_native.short_label()
                )
            } else {
                format!(
                    "Weights will download once into {} on first run.",
                    selected_native.cache_subdir()
                )
            };
            let tip_text = match selected_native {
                NativeOcrEngine::OpenThaiV2 => {
                    "Tip: Switch to PP-OCRv6 Tiny for CJK/50 languages, or AI Vision for tables/handwriting."
                }
                NativeOcrEngine::PpOcrV6 => {
                    "Tip: Switch to OpenThai 2.2 for Thai, or AI Vision for tables/handwriting."
                }
                NativeOcrEngine::Ocrs => {
                    "Tip: Switch to OpenThai 2.2 for Thai, PP-OCRv6 Tiny for CJK, or AI Vision for tables."
                }
            };
            let local_card = Frame::medium()
                .surface(SurfaceKind::Panel)
                .fill_width()
                .col()
                .theme(theme.clone())
                .density(density)
                .child(
                    UiText::new(status_text)
                        .xs()
                        .secondary()
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    UiText::new(tip_text)
                        .xs()
                        .muted()
                        .theme(theme.clone())
                        .density(density),
                );
            body = body.child(local_card);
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
                        Icon::new("text-scan-2")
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
            .id("text-extract-settings")
            .icon("settings")
            .tooltip("Open AI Providers in Settings")
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.close_text_extract_modal(cx);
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

        let mut modal = Modal::new("Extract Text")
            .id("text-extract-modal")
            .icon("text-scan-2")
            .subtitle(subtitle)
            .width(px(EXTRACT_MODAL_WIDTH))
            .theme(theme.clone())
            .density(density)
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| this.close_text_extract_modal(cx));
                }
            })
            .child(body)
            .leading(settings_btn);

        if let Some((task_id, _)) = active_job {
            let close_btn = Button::new("Close")
                .id("text-extract-close")
                .theme(theme.clone())
                .density(density)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| this.close_text_extract_modal(cx));
                    }
                });
            let stop_btn = Button::new("Cancel Extraction")
                .id("text-extract-stop")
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
                .id("text-extract-cancel")
                .theme(theme.clone())
                .density(density)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| this.close_text_extract_modal(cx));
                    }
                });
            let confirm_btn = Button::new("Extract Text")
                .id("text-extract-confirm")
                .icon("text-scan-2")
                .primary()
                .disabled(!can_extract)
                .theme(theme.clone())
                .density(density)
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            this.start_text_extraction(target_id, window, cx);
                        });
                    }
                });
            modal = modal.action(cancel_btn).action(confirm_btn);
        }

        Some(
            ModalBackdrop::new("text-extract-backdrop")
                .on_dismiss(move |_, cx| {
                    view.update(cx, |this, cx| this.close_text_extract_modal(cx));
                })
                .theme(theme.clone())
                .child(modal)
                .into_any_element(),
        )
    }

    pub(crate) fn start_text_extraction(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.text_extract_busy(id) {
            self.show_toast(
                SnackbarKind::Warning,
                "Text extraction already in progress for this image",
                cx,
            );
            return;
        }
        let Some(Payload::Image(image)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(image.asset) else {
            self.show_toast(
                SnackbarKind::Error,
                "Text extraction failed: image could not be opened",
                cx,
            );
            return;
        };

        let target = self.ai.config.ocr_target();
        let output_mode = self.ai.config.ocr.output_mode;
        let custom_prompt = {
            let trimmed = self.ai.config.ocr.custom_prompt.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };

        let (status, detail) = match &target {
            ModelTarget::Native { engine, .. } => {
                let parsed = NativeOcrEngine::parse(engine).unwrap_or(NativeOcrEngine::OpenThaiV2);
                let s = if parsed.is_ready() {
                    format!("Extracting text ({})…", parsed.short_label())
                } else {
                    format!("Downloading {} OCR model…", parsed.short_label())
                };
                (s, Some(format!("Local · {}", parsed.short_label())))
            }
            ModelTarget::Provider { provider_id, model } => {
                let resolved = match self.ai.config.resolve_provider(provider_id.as_deref()) {
                    Ok(cfg) => cfg,
                    Err(err) => {
                        self.show_toast(SnackbarKind::Error, err, cx);
                        return;
                    }
                };
                let eff_model = model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| resolved.model.trim())
                    .to_string();
                if eff_model.is_empty() {
                    self.show_toast(
                        SnackbarKind::Warning,
                        "No AI vision model selected in Extract Text or Settings → AI Providers",
                        cx,
                    );
                    return;
                }
                if let Some(m) = model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                    self.ai.config.remember_model_for(provider_id.as_deref(), m);
                    self.ai.config.save();
                }
                (
                    format!("Extracting text ({eff_model})…"),
                    Some(format!(
                        "{} · {eff_model}",
                        self.ai.config.provider_label_for(provider_id.as_deref())
                    )),
                )
            }
            ModelTarget::LocalFile { category, path } => (
                "Extracting text…".to_string(),
                Some(format!("{category}/{path}")),
            ),
            ModelTarget::WorkflowPreset { preset_id } => (
                "Extracting text…".to_string(),
                Some(format!("Preset · {preset_id}")),
            ),
        };

        self.text_extract.close_modal();

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (task_id, cancel_flag) = self.tasks.start_with_icon(
            TaskStart {
                kind: TaskKind::AiRequest,
                icon: "text-scan-2",
                title: "Extract Text".to_string(),
                detail,
                progress: None,
                cancellable: true,
            },
            cancel_flag,
        );

        let config = self.ai.config.clone();
        let python_worker = Arc::clone(&self.ai.python_worker);
        let worker_cancel = Arc::clone(&cancel_flag);
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let result = run_ocr_with_options(
                bytes.as_ref(),
                &target,
                &config,
                OcrOptions {
                    output_mode,
                    custom_prompt: custom_prompt.as_deref(),
                    cancel: Some(&worker_cancel),
                    python_worker: Some(&python_worker),
                },
            );
            let _ = tx.send(result);
        });
        self.text_extract.jobs.push(ExtractJob {
            task_id,
            id,
            status,
            anim: 0.0,
            cancel_flag,
            receiver: rx,
            outcome: None,
        });
        self.ensure_text_extract_pump(window, cx);
        self.request_task_pump(cx);
        cx.notify();
    }

    fn ensure_text_extract_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text_extract.pump {
            return;
        }
        self.text_extract.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let stop = this
                    .update(async_cx, |this, cx| {
                        this.poll_text_extractions(cx);
                        if this.text_extract.jobs.is_empty() {
                            this.text_extract.pump = false;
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

    fn poll_text_extractions(&mut self, cx: &mut Context<Self>) {
        for job in &mut self.text_extract.jobs {
            job.anim = (job.anim + 0.08) % 1.0;
            if job.outcome.is_some() {
                continue;
            }
            job.outcome = match job.receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("text extraction channel closed".to_string()))
                }
            };
        }

        let mut pending = Vec::new();
        let mut rest = Vec::new();
        for job in self.text_extract.jobs.drain(..) {
            if job.outcome.is_some() {
                pending.push(job);
            } else {
                rest.push(job);
            }
        }
        self.text_extract.jobs = rest;
        let mut retry = Vec::new();
        for job in pending {
            match self.finish_text_extraction(job, cx) {
                Finish::Done => {}
                Finish::Retry(job) => retry.push(job),
            }
        }
        self.text_extract.jobs.extend(retry);
        cx.notify();
    }

    fn finish_text_extraction(&mut self, job: ExtractJob, cx: &mut Context<Self>) -> Finish {
        if job.cancel_flag.load(Ordering::Relaxed) {
            return Finish::Done;
        }
        if self.session.active_modal().is_some() {
            return Finish::Retry(job);
        }
        let ExtractJob {
            task_id,
            id,
            status,
            anim,
            cancel_flag,
            receiver,
            outcome,
        } = job;
        let Some(result) = outcome else {
            return Finish::Done;
        };
        let ocr = match result {
            Ok(ocr) => ocr,
            Err(err) => {
                if err == "Cancelled" {
                    self.tasks.mark_cancelled(task_id, None);
                } else {
                    self.tasks.fail(task_id, err.clone());
                    self.show_toast(
                        SnackbarKind::Error,
                        format!("Text extraction failed: {err}"),
                        cx,
                    );
                }
                return Finish::Done;
            }
        };
        let text = ocr.text.trim().to_string();
        if text.is_empty() {
            self.tasks
                .complete(task_id, Some("No text found in image".to_string()));
            self.show_toast(SnackbarKind::Warning, "No text found in image", cx);
            return Finish::Done;
        }

        let document = self.session.document();
        let Some(object) = document.object(id) else {
            self.tasks.complete(task_id, None);
            return Finish::Done;
        };
        let parent = object.parent();
        let source_transform = object.transform();
        let Some(Payload::Image(image)) = document.object_payload(id) else {
            self.tasks.complete(task_id, None);
            return Finish::Done;
        };
        let source_size = Vec2::new(image.width, image.height);

        let mut payload = Text::new(&text);
        self.styles.recent.apply_to_text(&mut payload);
        let (width, height) = text_frame_size(
            &text,
            payload.font_size,
            payload.line_height,
            payload.padding,
        );
        payload.width = width;
        payload.height = height;
        payload.ensure_height_for_content();
        let text_size = Vec2::new(payload.width, payload.height);
        let transform =
            extracted_text_transform(source_transform, source_size, text_size, EXTRACT_GAP);

        match self.session.exec(AddObject {
            name: "Extracted Text".to_string(),
            object: NewObject::Text(payload),
            transform,
            parent,
        }) {
            OpResult::Done(_) => {
                self.session.set_mode(EditorMode::Object);
                self.session.set_tool(ToolKind::Select);
                let msg = match ocr.model.as_deref() {
                    Some(m) if ocr.engine == "ai" => format!("Text extracted ({m})"),
                    _ => "Text extracted from image".to_string(),
                };
                self.tasks.complete(task_id, Some(msg.clone()));
                self.show_toast(SnackbarKind::Info, msg, cx);
                Finish::Done
            }
            OpResult::Rejected(OpReject::ModalBusy) => Finish::Retry(ExtractJob {
                task_id,
                id,
                status,
                anim,
                cancel_flag,
                receiver,
                outcome: Some(Ok(ocr)),
            }),
            OpResult::Rejected(_) => {
                let err = "Could not create text";
                self.tasks.fail(task_id, err);
                self.show_toast(
                    SnackbarKind::Error,
                    format!("Text extraction failed: {err}"),
                    cx,
                );
                Finish::Done
            }
        }
    }

    pub(super) fn text_extract_progress_overlay(
        &self,
        theme: &Theme,
        density: Density,
    ) -> Option<AnyElement> {
        if self.text_extract.jobs.is_empty() {
            return None;
        }
        let viewport = self.session.context().viewport();
        let gap = theme.frame.gap(FrameTier::Medium);
        let mut layer = div().absolute().inset_0();
        let mut any = false;
        for job in &self.text_extract.jobs {
            let Some(aabb) = self.session.document().world_aabb(job.id) else {
                continue;
            };
            any = true;
            let min = viewport.world_to_screen(aabb.min);
            let max = viewport.world_to_screen(aabb.max);
            let left = min.x.min(max.x);
            let bottom = min.y.max(max.y);
            let width = (max.x - min.x).abs().max(120.0);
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
                                        Icon::new("text-scan-2")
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
        if !any {
            return None;
        }
        Some(layer.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{extracted_text_transform, text_frame_size};
    use duckx_core::{Transform2D, Vec2};

    #[test]
    fn text_lands_below_the_source_image() {
        let source = Transform2D {
            translation: Vec2::new(10.0, 20.0),
            ..Transform2D::IDENTITY
        };
        let placed =
            extracted_text_transform(source, Vec2::new(100.0, 50.0), Vec2::new(80.0, 40.0), 16.0);
        assert_eq!(placed.translation, Vec2::new(10.0, 86.0));
        let text_aabb = placed.world_aabb(Vec2::new(80.0, 40.0));
        let source_aabb = source.world_aabb(Vec2::new(100.0, 50.0));
        assert!(text_aabb.min.y >= source_aabb.max.y + 16.0 - 0.01);
        assert!((text_aabb.min.x - source_aabb.min.x).abs() < 0.01);
    }

    #[test]
    fn text_frame_grows_with_lines_and_clamps_width() {
        let (width, height) = text_frame_size("hi", 24.0, 30.0, 2.0);
        assert!((width - 80.0).abs() < 0.01);
        assert!(height >= 36.0);

        let long = "x".repeat(400);
        let (width, _) = text_frame_size(&long, 24.0, 30.0, 2.0);
        assert!((width - 720.0).abs() < 0.01);

        let lines = "a\nb\nc";
        let (_, short_h) = text_frame_size("a", 24.0, 30.0, 2.0);
        let (_, tall_h) = text_frame_size(lines, 24.0, 30.0, 2.0);
        assert!(tall_h > short_h);
    }
}
