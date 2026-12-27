//! Add-on tool runner (`duckx.Tool`) for image objects.
//!
//! Every enabled add-on tool is reachable from the image context menu:
//! - `upscale` and `remove-bg` capabilities get first-class `Upscale Image` /
//!   `Remove Background` entries.
//! - Every other capability (except `ocr` / `translate`, which have dedicated flows) is listed
//!   under `Add-on Tools`.
//!
//! Runs on the shared warm [`duckx_services::plugins::SharedPythonWorker`] on a background
//! thread tracked by [`crate::tasks::TaskManager`] with cancellation support. Image results
//! become a new image object beside the source; text results become a new text object below it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use duckx_services::models::{ModelCategory, ModelRegistry};
use duckx_services::plugins::{
    PluginError, PluginToolSchema, ToolRunOutput, normalize_capability, run_image_tool,
};
use gpui::{Context, Window};
use gpui_duckx::{ContextMenuItem, SnackbarKind};

use super::*;
use crate::ai::ModelTarget;
use crate::tasks::{TaskId, TaskKind, TaskStart};

const CAP_OCR: &str = "ocr";
const CAP_TRANSLATE: &str = "translate";
const CAP_UPSCALE: &str = "upscale";
const CAP_REMOVE_BG: &str = "remove-bg";
const RESULT_GAP: f32 = 24.0;

struct ToolJobResult {
    output: ToolRunOutput,
    /// Pixel dimensions of `output.image` (decoded on the worker thread).
    dims: Option<(u32, u32)>,
}

struct PluginToolJob {
    task_id: TaskId,
    source: ObjectId,
    title: String,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<ToolJobResult, String>>,
    outcome: Option<Result<ToolJobResult, String>>,
}

#[derive(Default)]
pub(super) struct PluginToolRuntime {
    jobs: Vec<PluginToolJob>,
    pump: bool,
}

impl PluginToolRuntime {
    pub(crate) fn reset(&mut self) {
        for job in self.jobs.drain(..) {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.pump = false;
    }
}

fn builtin_label(capability: &str) -> Option<(&'static str, &'static str)> {
    match capability {
        CAP_UPSCALE => Some(("Upscale Image", "arrows-maximize")),
        CAP_REMOVE_BG => Some(("Remove Background", "eraser")),
        _ => None,
    }
}

fn tool_display_title(tool: &PluginToolSchema) -> String {
    let title = tool.title.trim();
    if title.is_empty() {
        tool.id.clone()
    } else {
        title.to_string()
    }
}

/// Context-menu entries for `tools` (already filtered to enabled add-ons).
fn build_menu_items(tools: &[PluginToolSchema], busy: bool) -> Vec<ContextMenuItem> {
    let mut top = Vec::new();
    let mut generic = Vec::new();
    let mut seen_builtin: Vec<String> = Vec::new();
    for tool in tools {
        let cap = normalize_capability(&tool.capability);
        if cap == CAP_OCR || cap == CAP_TRANSLATE {
            continue;
        }
        let id = format!("plugin_tool:{}", tool.id);
        if let Some((label, icon)) = builtin_label(&cap) {
            let first = !seen_builtin.contains(&cap);
            seen_builtin.push(cap);
            let text = if first {
                label.to_string()
            } else {
                format!("{label} · {}", tool_display_title(tool))
            };
            top.push(
                ContextMenuItem::action(id, text)
                    .with_icon(icon)
                    .disabled(busy),
            );
        } else {
            generic.push(
                ContextMenuItem::action(id, tool_display_title(tool))
                    .with_icon("puzzle")
                    .disabled(busy),
            );
        }
    }
    if !generic.is_empty() {
        top.push(
            ContextMenuItem::action("plugin_tools", "Add-on Tools")
                .with_icon("puzzle")
                .with_submenu(generic),
        );
    }
    top
}

impl Editor {
    fn enabled_plugin_tools(&self) -> Vec<PluginToolSchema> {
        let mut out = Vec::new();
        for plugin in &self.ai.installed_plugins {
            if plugin.enabled {
                out.extend(self.ai.plugin_schema_cache.plugin_tools_for(plugin));
            }
        }
        out
    }

    pub(crate) fn plugin_tool_busy(&self, id: ObjectId) -> bool {
        self.plugin_tools.jobs.iter().any(|job| job.source == id)
    }

    /// Image context-menu entries for all enabled add-on tools (empty when none are installed).
    pub(super) fn plugin_tool_menu_items(&self, target: ObjectId) -> Vec<ContextMenuItem> {
        build_menu_items(&self.enabled_plugin_tools(), self.plugin_tool_busy(target))
    }

    pub(crate) fn cancel_plugin_tools(&mut self) {
        self.plugin_tools.reset();
    }

    pub(crate) fn cancel_plugin_tool_task(&mut self, task_id: TaskId) {
        self.plugin_tools.jobs.retain(|job| {
            if job.task_id == task_id {
                job.cancel_flag.store(true, Ordering::Relaxed);
                false
            } else {
                true
            }
        });
    }

    pub(super) fn start_plugin_tool(
        &mut self,
        source: ObjectId,
        tool_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugin_tool_busy(source) {
            self.show_toast(
                SnackbarKind::Warning,
                "An add-on tool is already running on this image",
                cx,
            );
            return;
        }
        let Some(tool) = self
            .enabled_plugin_tools()
            .into_iter()
            .find(|t| t.id == tool_id)
        else {
            self.show_toast(
                SnackbarKind::Error,
                format!("Add-on tool `{tool_id}` is not available (is its add-on enabled?)"),
                cx,
            );
            return;
        };
        let Some(Payload::Image(image)) = self.session.document().object_payload(source) else {
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(image.asset) else {
            self.show_toast(
                SnackbarKind::Error,
                "Add-on tool failed: image could not be opened",
                cx,
            );
            return;
        };

        let capability = normalize_capability(&tool.capability);
        let mut params = serde_json::Map::new();
        match self.ai.config.tool_target(&capability).cloned() {
            Some(ModelTarget::LocalFile { category, path }) => {
                let cat = ModelCategory::parse(&category).unwrap_or(ModelCategory::Custom);
                let registry = ModelRegistry::scan_default(&self.ai.config.extra_model_paths);
                let Some(entry) = registry.find(cat, &path) else {
                    self.show_toast(
                        SnackbarKind::Error,
                        format!("Local model `{category}/{path}` was not found"),
                        cx,
                    );
                    return;
                };
                params.insert("model".into(), entry.relative_path.clone().into());
                params.insert(
                    "model_path".into(),
                    entry.absolute_path.display().to_string().into(),
                );
                params.insert("category".into(), entry.category.dir_name().into());
            }
            Some(ModelTarget::WorkflowPreset { preset_id }) => {
                self.show_toast(
                    SnackbarKind::Warning,
                    format!(
                        "`{capability}` is assigned to Workflow Preset `{preset_id}`. Place the preset on the canvas or change it in Settings → Models & Add-ons."
                    ),
                    cx,
                );
                return;
            }
            _ => {}
        }

        let title = tool_display_title(&tool);
        let icon = builtin_label(&capability).map_or("puzzle", |(_, icon)| icon);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (task_id, cancel_flag) = self.tasks.start_with_icon(
            TaskStart {
                kind: TaskKind::AiRequest,
                icon,
                title: title.clone(),
                detail: Some(format!("Add-on tool · {capability}")),
                progress: None,
                cancellable: true,
            },
            cancel_flag,
        );

        let worker = Arc::clone(&self.ai.python_worker);
        let worker_cancel = Arc::clone(&cancel_flag);
        let params = serde_json::Value::Object(params);
        let run_id = tool.id.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let result = run_image_tool(
                &worker,
                &run_id,
                bytes.as_ref(),
                params,
                Some(worker_cancel),
                |ev| {
                    if let duckx_services::plugins::WorkerEvent::Log { message } = ev {
                        log::info!("[plugin:{run_id}] {message}");
                    }
                },
            )
            .map_err(|err| match err {
                PluginError::Cancelled => "Cancelled".to_string(),
                other => other.to_string(),
            })
            .and_then(|output| {
                let dims = match output.image.as_deref() {
                    Some(img) => {
                        let decoded = duckx_render::decode_image_bytes(img).map_err(|e| {
                            format!("Add-on returned an unreadable image: {e}")
                        })?;
                        Some((decoded.width, decoded.height))
                    }
                    None => None,
                };
                Ok(ToolJobResult { output, dims })
            });
            let _ = tx.send(result);
        });
        self.plugin_tools.jobs.push(PluginToolJob {
            task_id,
            source,
            title,
            cancel_flag,
            receiver: rx,
            outcome: None,
        });
        self.ensure_plugin_tool_pump(window, cx);
        self.request_task_pump(cx);
        cx.notify();
    }

    fn ensure_plugin_tool_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_tools.pump {
            return;
        }
        self.plugin_tools.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let stop = this
                    .update(async_cx, |this, cx| {
                        this.poll_plugin_tools(cx);
                        if this.plugin_tools.jobs.is_empty() {
                            this.plugin_tools.pump = false;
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

    fn poll_plugin_tools(&mut self, cx: &mut Context<Self>) {
        for job in &mut self.plugin_tools.jobs {
            if job.outcome.is_some() {
                continue;
            }
            job.outcome = match job.receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("add-on tool channel closed".to_string()))
                }
            };
        }
        let (finished, running): (Vec<_>, Vec<_>) = std::mem::take(&mut self.plugin_tools.jobs)
            .into_iter()
            .partition(|job| job.outcome.is_some());
        self.plugin_tools.jobs = running;
        let mut retry = Vec::new();
        for job in finished {
            if let Some(job) = self.finish_plugin_tool(job, cx) {
                retry.push(job);
            }
        }
        self.plugin_tools.jobs.extend(retry);
        cx.notify();
    }

    /// Returns `Some(job)` when the result must wait (a modal is open).
    fn finish_plugin_tool(
        &mut self,
        job: PluginToolJob,
        cx: &mut Context<Self>,
    ) -> Option<PluginToolJob> {
        if job.cancel_flag.load(Ordering::Relaxed) {
            return None;
        }
        if self.session.active_modal().is_some() {
            return Some(job);
        }
        let PluginToolJob {
            task_id,
            source,
            title,
            outcome,
            ..
        } = job;
        let done = match outcome? {
            Ok(done) => done,
            Err(err) => {
                if err == "Cancelled" {
                    self.tasks.mark_cancelled(task_id, None);
                } else {
                    self.tasks.fail(task_id, err.clone());
                    self.show_toast(
                        SnackbarKind::Error,
                        format!("{title} failed: {err}"),
                        cx,
                    );
                }
                return None;
            }
        };

        let document = self.session.document();
        let Some(object) = document.object(source) else {
            self.tasks.complete(task_id, None);
            return None;
        };
        let parent = object.parent();
        let src_transform = object.transform();
        let base_name = object.name().trim().to_string();
        let Some(Payload::Image(src_image)) = document.object_payload(source) else {
            self.tasks.complete(task_id, None);
            return None;
        };
        let src_size = Vec2::new(src_image.width, src_image.height);
        let src_aabb = document
            .world_aabb(source)
            .unwrap_or_else(|| src_transform.world_aabb(src_size));
        let extra_commands = done.output.commands.clone();
        if !extra_commands.is_empty()
            && let Err(err) =
                super::plugin_scripts::apply_plugin_commands(self, &title, &extra_commands, cx)
        {
            self.tasks.fail(task_id, err.clone());
            self.show_toast(SnackbarKind::Error, err, cx);
            return None;
        }

        if let (Some(bytes), Some((dw, dh))) = (done.output.image.clone(), done.dims) {
            let out_h = (src_size.x * dh as f32 / dw.max(1) as f32).max(1.0);
            let name = if base_name.is_empty() {
                title.clone()
            } else {
                format!("{base_name} ({title})")
            };
            let transform = Transform2D {
                translation: Vec2::new(src_aabb.max.x + RESULT_GAP, src_aabb.min.y),
                rotation: 0.0,
                scale: src_transform.scale,
            };
            match self.session.exec(AddObject {
                name,
                object: NewObject::Image {
                    width: src_size.x,
                    height: out_h,
                    bytes,
                },
                transform,
                parent,
            }) {
                OpResult::Done(new_id) => {
                    self.session.select_only(new_id);
                    let msg = format!("{title} finished ({dw}×{dh})");
                    self.tasks.complete(task_id, Some(msg.clone()));
                    self.show_toast(SnackbarKind::Success, msg, cx);
                }
                OpResult::Rejected(_) => {
                    let err = "Could not add the result image";
                    self.tasks.fail(task_id, err);
                    self.show_toast(SnackbarKind::Error, format!("{title} failed: {err}"), cx);
                }
            }
            return None;
        }

        if let Some(text) = done.output.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            let mut payload = Text::new(text);
            self.styles.recent.apply_to_text(&mut payload);
            let (width, height) = super::text_extract::text_frame_size(
                text,
                payload.font_size,
                payload.line_height,
                payload.padding,
            );
            payload.width = width;
            payload.height = height;
            payload.ensure_height_for_content();
            let text_size = Vec2::new(payload.width, payload.height);
            let transform = super::text_extract::extracted_text_transform(
                src_transform,
                src_size,
                text_size,
                RESULT_GAP,
            );
            match self.session.exec(AddObject {
                name: title.clone(),
                object: NewObject::Text(payload),
                transform,
                parent,
            }) {
                OpResult::Done(_) => {
                    let msg = format!("{title} finished");
                    self.tasks.complete(task_id, Some(msg.clone()));
                    self.show_toast(SnackbarKind::Success, msg, cx);
                }
                OpResult::Rejected(_) => {
                    let err = "Could not add the result text";
                    self.tasks.fail(task_id, err);
                    self.show_toast(SnackbarKind::Error, format!("{title} failed: {err}"), cx);
                }
            }
            return None;
        }

        let mut summary = done.output.outputs.to_string();
        if summary.chars().count() > 160 {
            summary = summary.chars().take(160).collect::<String>() + "…";
        }
        let msg = format!("{title} finished (no image or text output): {summary}");
        self.tasks.complete(task_id, Some(msg.clone()));
        self.show_toast(SnackbarKind::Info, msg, cx);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(id: &str, capability: &str, title: &str) -> PluginToolSchema {
        PluginToolSchema {
            id: id.into(),
            capability: capability.into(),
            title: title.into(),
            description: String::new(),
            plugin_id: "p".into(),
        }
    }

    #[test]
    fn menu_skips_ocr_and_translate_and_groups_generic_tools() {
        let items = build_menu_items(
            &[
                tool("a.ocr", "ocr", "OCR"),
                tool("a.tr", "Translate", "Tr"),
                tool("a.up", "upscale", "Real-ESRGAN"),
                tool("a.up2", "UPSCALE", "SwinIR"),
                tool("a.bg", "remove_bg", "RMBG"),
                tool("a.hello", "greeting", "Hello"),
            ],
            false,
        );
        // Upscale (2), Remove Background, Add-on Tools submenu.
        assert_eq!(items.len(), 4);
    }

    #[test]
    fn menu_empty_without_tools() {
        assert!(build_menu_items(&[], false).is_empty());
        assert!(build_menu_items(&[tool("a.ocr", "ocr", "")], false).is_empty());
    }
}
