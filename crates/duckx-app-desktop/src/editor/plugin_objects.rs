//! Runtime manager for custom canvas objects (`Payload::PluginObject` / `duckx.Object`).
//!
//! Renders `duckx.Object.render(ctx, width=..., height=..., **params)` asynchronously on the
//! shared warm [`duckx_services::plugins::SharedPythonWorker`], parses inline SVG or raster
//! file outputs via [`duckx_services::plugins::parse_object_render_output`], and persists the
//! resulting bytes into the object's non-history cache asset (`Session::set_plugin_object_cache`)
//! so both the Desktop canvas and headless `duckx-cli export` display it immediately.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use duckx_core::{AddObject, NewObject, ObjectId, Payload, PluginObject, Transform2D, Vec2};
use duckx_services::plugins::{PluginError, PluginObjectSchema, parse_object_render_output};
use gpui::{Context, Window};
use gpui_duckx::SnackbarKind;

use super::Editor;

struct PluginObjectJob {
    id: ObjectId,
    render_hash: u64,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<(Vec<u8>, String), String>>,
}

#[derive(Default)]
pub(crate) struct PluginObjectsRuntime {
    /// Last `PluginObject::render_hash()` successfully rendered or skipped (missing add-on).
    last_hash: HashMap<ObjectId, u64>,
    /// Objects currently awaiting a worker render.
    inflight: Vec<PluginObjectJob>,
    /// Last error per object (shown as toast on manual refresh or tooltip).
    errors: HashMap<ObjectId, String>,
    pump: bool,
}

impl PluginObjectsRuntime {
    pub(crate) fn reset(&mut self) {
        for job in self.inflight.drain(..) {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.last_hash.clear();
        self.errors.clear();
        self.pump = false;
    }

    pub(crate) fn is_rendering(&self, id: ObjectId) -> bool {
        self.inflight.iter().any(|j| j.id == id)
    }

    pub(crate) fn error_for(&self, id: ObjectId) -> Option<&str> {
        self.errors.get(&id).map(String::as_str)
    }
}

impl Editor {
    /// Places a `duckx.Object` schema at the current viewport center in one undo step and
    /// immediately triggers its first render.
    pub(crate) fn place_plugin_object(
        &mut self,
        schema: &PluginObjectSchema,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut obj = self.ai.plugin_object_for_schema(schema);
        let center = self.session.context().viewport().center();
        let transform = Transform2D {
            translation: Vec2::new(center.x - obj.width * 0.5, center.y - obj.height * 0.5),
            ..Transform2D::IDENTITY
        };
        obj.set_frame_size(obj.width, obj.height);
        let name = obj.display_title().to_string();
        match self.session.exec(AddObject {
            name,
            object: NewObject::PluginObject(obj),
            transform,
            parent: None,
        }) {
            duckx_core::OpResult::Done(id) => {
                self.session.select_only(id);
                self.spawn_plugin_object_render(id, window, cx);
                cx.notify();
            }
            duckx_core::OpResult::Rejected(_) => {
                self.show_toast(
                    SnackbarKind::Error,
                    "Could not place plugin object",
                    cx,
                );
            }
        }
    }

    /// Forces a fresh render for `id` (e.g. from the ObjectBar Refresh button).
    pub(crate) fn refresh_plugin_object(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.plugin_objects.last_hash.remove(&id);
        self.plugin_objects.errors.remove(&id);
        self.spawn_plugin_object_render(id, window, cx);
        cx.notify();
    }

    /// Checks all visible `Payload::PluginObject` entities in the document and schedules
    /// background renders for any object whose `render_hash()` changed (or lacks a cache asset).
    pub(crate) fn sync_plugin_objects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut to_render = Vec::new();
        let mut alive = HashSet::new();
        let doc = self.session.document();
        for (id, _) in doc.iter_objects() {
            let Some(Payload::PluginObject(obj)) = doc.object_payload(id) else {
                continue;
            };
            alive.insert(id);
            let hash = obj.render_hash();
            if self.plugin_objects.is_rendering(id) {
                continue;
            }
            let already_rendered = self.plugin_objects.last_hash.get(&id).copied() == Some(hash);
            if already_rendered && obj.cached_asset.is_some() {
                continue;
            }
            if already_rendered && self.plugin_objects.errors.contains_key(&id) {
                continue;
            }
            // Only trigger if the owning object schema is currently registered & enabled.
            let available = self
                .ai
                .plugin_objects
                .iter()
                .any(|s| s.type_id == obj.type_id);
            if available {
                to_render.push(id);
            }
        }
        self.plugin_objects
            .last_hash
            .retain(|id, _| alive.contains(id));
        self.plugin_objects
            .errors
            .retain(|id, _| alive.contains(id));

        for id in to_render {
            self.spawn_plugin_object_render(id, window, cx);
        }
    }

    fn spawn_plugin_object_render(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugin_objects.is_rendering(id) {
            return;
        }
        let Some(Payload::PluginObject(obj)) = self.session.document().object_payload(id) else {
            return;
        };
        let hash = obj.render_hash();
        let type_id = obj.type_id.clone();
        let inputs = serde_json::json!({
            "width": obj.width,
            "height": obj.height,
            "content_scale": obj.content_scale,
        });
        let params = obj.params.clone();
        let worker = Arc::clone(&self.ai.python_worker);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel_flag);
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let res = worker
                .execute_object(&type_id, inputs, params, Some(worker_cancel), |_| {})
                .and_then(|out| parse_object_render_output(&out))
                .map_err(|err| match err {
                    PluginError::Cancelled => "Cancelled".to_string(),
                    other => other.to_string(),
                });
            let _ = tx.send(res);
        });
        self.plugin_objects.last_hash.insert(id, hash);
        self.plugin_objects.inflight.push(PluginObjectJob {
            id,
            render_hash: hash,
            cancel_flag,
            receiver: rx,
        });
        self.ensure_plugin_object_pump(window, cx);
    }

    fn ensure_plugin_object_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_objects.pump {
            return;
        }
        self.plugin_objects.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let stop = this
                    .update(async_cx, |this, cx| {
                        this.poll_plugin_objects(cx);
                        if this.plugin_objects.inflight.is_empty() {
                            this.plugin_objects.pump = false;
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

    fn poll_plugin_objects(&mut self, cx: &mut Context<Self>) {
        let mut remaining = Vec::new();
        let mut changed = false;
        for job in std::mem::take(&mut self.plugin_objects.inflight) {
            match job.receiver.try_recv() {
                Ok(Ok((bytes, format))) => {
                    if let Some(Payload::PluginObject(cur)) =
                        self.session.document().object_payload(job.id)
                    {
                        if cur.render_hash() == job.render_hash {
                            self.session.set_plugin_object_cache(job.id, &bytes, format);
                            self.plugin_objects.errors.remove(&job.id);
                            changed = true;
                        } else {
                            // Object changed while rendering; let next sync re-render cleanly.
                            self.plugin_objects.last_hash.remove(&job.id);
                        }
                    }
                }
                Ok(Err(err)) => {
                    if err != "Cancelled" {
                        self.plugin_objects.errors.insert(job.id, err.clone());
                        self.show_toast(
                            SnackbarKind::Error,
                            format!("Plugin object render failed: {err}"),
                            cx,
                        );
                        changed = true;
                    }
                }
                Err(TryRecvError::Empty) => remaining.push(job),
                Err(TryRecvError::Disconnected) => {
                    self.plugin_objects.last_hash.remove(&job.id);
                }
            }
        }
        self.plugin_objects.inflight = remaining;
        if changed {
            cx.notify();
        }
    }

    /// Undoable param update helper for the compact `PluginObject` `ObjectBar`.
    pub(crate) fn update_plugin_object_param(
        &mut self,
        id: ObjectId,
        key: &str,
        value: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::PluginObject(mut obj)) = self.session.document().object_payload(id)
        else {
            return;
        };
        if !obj.params.is_object() {
            obj.params = serde_json::Value::Object(serde_json::Map::new());
        }
        if let Some(map) = obj.params.as_object_mut() {
            map.insert(key.to_string(), value);
        }
        self.session.exec(duckx_core::ApplyPayloads {
            updates: vec![(id, Payload::PluginObject(obj))],
            transforms: Vec::new(),
            coalesce: true,
        });
        self.spawn_plugin_object_render(id, window, cx);
        cx.notify();
    }

    /// Compact `ObjectBar` for a selected `Payload::PluginObject`.
    pub(crate) fn plugin_object_bar(
        &self,
        id: ObjectId,
        obj: &PluginObject,
        theme: &gpui_duckx::Theme,
        density: gpui_duckx::Density,
        cx: &mut Context<Self>,
    ) -> gpui_duckx::ObjectBar {
        use gpui::{IntoElement, ParentElement, SharedString, Styled};
        use gpui_duckx::{Button, Dropdown, DropdownOption, ObjectBar, ObjectBarItem, TextInput};

        let weak = cx.entity().downgrade();
        let mut items: Vec<ObjectBarItem> = Vec::new();
        for def in &obj.param_defs {
            let key = def.key.clone();
            let current = obj
                .params
                .get(&key)
                .cloned()
                .unwrap_or_else(|| def.default.clone());
            match &def.kind {
                duckx_core::CustomParamKind::String => {
                    let val = current.as_str().unwrap_or("").to_string();
                    let w = weak.clone();
                    let k = key.clone();
                    let input = TextInput::new(SharedString::from(format!("po-str-{key}")), val)
                        .placeholder(def.label.clone())
                        .compact()
                        .theme(theme.clone())
                        .density(density)
                        .on_change(move |text, window, cx| {
                            let _ = w.update(cx, |this, cx| {
                                this.update_plugin_object_param(
                                    id,
                                    &k,
                                    serde_json::json!(text),
                                    window,
                                    cx,
                                );
                            });
                        });
                    items.push(
                        ObjectBarItem::custom(
                            gpui::div().w(gpui::px(140.0)).child(input).into_any_element(),
                        )
                        .into(),
                    );
                }
                duckx_core::CustomParamKind::Int { min, max } => {
                    let val = current.as_i64().unwrap_or(*min) as f32;
                    let w = weak.clone();
                    let k = key.clone();
                    items.push(
                        ObjectBarItem::number(
                            format!("po-int-{key}"),
                            val,
                            (*min as f32)..=(*max as f32),
                        )
                        .icon("hash")
                        .step(1.0)
                        .integer()
                        .tooltip(def.label.clone())
                        .on_change(move |v, window, cx| {
                            let _ = w.update(cx, |this, cx| {
                                this.update_plugin_object_param(
                                    id,
                                    &k,
                                    serde_json::json!(v.round() as i64),
                                    window,
                                    cx,
                                );
                            });
                        })
                        .into(),
                    );
                }
                duckx_core::CustomParamKind::Float { min, max, step } => {
                    let val = current.as_f64().unwrap_or(f64::from(*min)) as f32;
                    let w = weak.clone();
                    let k = key.clone();
                    items.push(
                        ObjectBarItem::number(format!("po-flt-{key}"), val, *min..=*max)
                            .icon("adjustments")
                            .step(*step)
                            .tooltip(def.label.clone())
                            .on_change(move |v, window, cx| {
                                let _ = w.update(cx, |this, cx| {
                                    this.update_plugin_object_param(
                                        id,
                                        &k,
                                        serde_json::json!(v),
                                        window,
                                        cx,
                                    );
                                });
                            })
                            .into(),
                    );
                }
                duckx_core::CustomParamKind::Bool => {
                    let active = current.as_bool().unwrap_or(false);
                    let w = weak.clone();
                    let k = key.clone();
                    items.push(
                        ObjectBarItem::icon_button(
                            format!("po-bool-{key}"),
                            if active { "check" } else { "square" },
                        )
                        .selected(active)
                        .tooltip(def.label.clone())
                        .on_click(move |window, cx| {
                            let _ = w.update(cx, |this, cx| {
                                this.update_plugin_object_param(
                                    id,
                                    &k,
                                    serde_json::json!(!active),
                                    window,
                                    cx,
                                );
                            });
                        })
                        .into(),
                    );
                }
                duckx_core::CustomParamKind::Enum { options } => {
                    let cur = current
                        .as_str()
                        .unwrap_or_else(|| options.first().map(String::as_str).unwrap_or(""))
                        .to_string();
                    let dd_opts: Vec<DropdownOption> = options
                        .iter()
                        .map(|o| DropdownOption::new(o.clone(), o.clone()))
                        .collect();
                    let w = weak.clone();
                    let k = key.clone();
                    let dd = Dropdown::new(
                        SharedString::from(format!("po-enum-{key}")),
                        dd_opts,
                        Some(SharedString::from(cur)),
                    )
                    .compact()
                    .theme(theme.clone())
                    .density(density)
                    .on_select(move |val, window, cx| {
                        let _ = w.update(cx, |this, cx| {
                            this.update_plugin_object_param(
                                id,
                                &k,
                                serde_json::json!(val.to_string()),
                                window,
                                cx,
                            );
                        });
                    });
                    items.push(ObjectBarItem::custom(dd.into_any_element()).into());
                }
                duckx_core::CustomParamKind::Color => {
                    let rgb = current
                        .as_array()
                        .filter(|a| a.len() >= 3)
                        .map(|a| {
                            [
                                a[0].as_u64().unwrap_or(59) as u8,
                                a[1].as_u64().unwrap_or(130) as u8,
                                a[2].as_u64().unwrap_or(246) as u8,
                            ]
                        })
                        .unwrap_or([59, 130, 246]);
                    let hex = ((u32::from(rgb[0])) << 16)
                        | ((u32::from(rgb[1])) << 8)
                        | u32::from(rgb[2]);
                    let presets: &[(&str, [u8; 3])] = &[
                        ("Blue", [59, 130, 246]),
                        ("Emerald", [16, 185, 129]),
                        ("Amber", [245, 158, 11]),
                        ("Rose", [244, 63, 94]),
                        ("Violet", [139, 92, 246]),
                        ("Slate", [71, 85, 105]),
                    ];
                    let w = weak.clone();
                    let k = key.clone();
                    let cur_idx = presets.iter().position(|(_, c)| *c == rgb).unwrap_or(0);
                    let next_rgb = presets[(cur_idx + 1) % presets.len()].1;
                    let swatch = Button::new(SharedString::from(format!("po-col-{key}")))
                        .ghost()
                        .icon("palette")
                        .tooltip(format!("{} (#{hex:06x}) · Click to cycle", def.label))
                        .on_click(move |window, cx| {
                            let _ = w.update(cx, |this, cx| {
                                this.update_plugin_object_param(
                                    id,
                                    &k,
                                    serde_json::json!([next_rgb[0], next_rgb[1], next_rgb[2]]),
                                    window,
                                    cx,
                                );
                            });
                        });
                    items.push(ObjectBarItem::custom(swatch.into_any_element()).into());
                }
                duckx_core::CustomParamKind::ModelFile { .. } => {}
            }
        }

        let w = weak;
        let is_busy = self.plugin_objects.is_rendering(id);
        let refresh_btn = Button::new("po-refresh")
            .ghost()
            .icon("refresh")
            .disabled(is_busy)
            .tooltip(if let Some(err) = self.plugin_objects.error_for(id) {
                format!("Re-render (last error: {err})")
            } else {
                "Re-render plugin object".to_string()
            })
            .on_click(move |window, cx| {
                let _ = w.update(cx, |this, cx| {
                    this.refresh_plugin_object(id, window, cx);
                });
            });
        items.push(ObjectBarItem::custom(refresh_btn.into_any_element()).into());

        ObjectBar::empty().id("plugin-object-bar").section(items)
    }
}
