//! Desktop runtime for declarative add-on UI extensions (Task 9).
//!
//! Coordinates all 6 extension points declared via `duckx.Panel`, `duckx.UiTool`,
//! `duckx.ObjectBarWidget`, `duckx.MenuItem`, `duckx.Modal`, and `duckx.Keybinding`:
//! renders panels/modals with `gpui-duckx`'s Floating Island components and dispatches
//! events asynchronously to the shared warm [`duckx_services::plugins::SharedPythonWorker`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use duckx_core::build_session_snapshot;
use duckx_services::plugins::{PluginError, PluginUiWidget, ScriptExecResult};
use gpui::{AnyElement, Context, Window};
use gpui_duckx::{PluginUiEvent, PluginUiWidgetProps, SnackbarKind};

use super::Editor;

struct UiEventJob {
    handler_id: String,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<ScriptExecResult, String>>,
}

#[derive(Default)]
pub(crate) struct PluginUiRuntime {
    pub(crate) open_panels: HashSet<String>,
    pub(crate) panel_values: HashMap<String, serde_json::Map<String, serde_json::Value>>,
    pub(crate) dynamic_panel_widgets: HashMap<String, Vec<PluginUiWidget>>,
    pub(crate) active_modal: Option<String>,
    pub(crate) modal_values: serde_json::Map<String, serde_json::Value>,
    pub(crate) active_plugin_tool: Option<String>,
    jobs: Vec<UiEventJob>,
    pump: bool,
}

impl PluginUiRuntime {
    pub(crate) fn close_popovers(&mut self) {
        self.active_modal = None;
        self.active_plugin_tool = None;
    }

    pub(crate) fn reset(&mut self) {
        for job in self.jobs.drain(..) {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.open_panels.clear();
        self.panel_values.clear();
        self.dynamic_panel_widgets.clear();
        self.active_modal = None;
        self.modal_values.clear();
        self.active_plugin_tool = None;
        self.pump = false;
    }

    pub(crate) fn is_busy(&self, handler_id: &str) -> bool {
        self.jobs.iter().any(|j| j.handler_id == handler_id)
    }
}

#[allow(dead_code)]
fn convert_widget(
    w: &PluginUiWidget,
    values: &serde_json::Map<String, serde_json::Value>,
) -> PluginUiWidgetProps {
    match w {
        PluginUiWidget::Label { text, muted } => PluginUiWidgetProps::Label {
            text: text.clone().into(),
            muted: *muted,
        },
        PluginUiWidget::Button {
            action_id,
            label,
            icon,
            variant,
        } => PluginUiWidgetProps::Button {
            action_id: action_id.clone().into(),
            label: label.clone().into(),
            icon: icon.clone().map(Into::into),
            primary: variant.as_deref() == Some("primary"),
        },
        PluginUiWidget::Toggle { key, label, default } => PluginUiWidgetProps::Toggle {
            key: key.clone().into(),
            label: label.clone().into(),
            checked: values.get(key).and_then(|v| v.as_bool()).unwrap_or(*default),
        },
        PluginUiWidget::Number {
            key,
            label,
            default,
            ..
        } => PluginUiWidgetProps::TextDisplay {
            key: key.clone().into(),
            label: label.clone().into(),
            value: values
                .get(key)
                .and_then(|v| v.as_f64())
                .map(|v| format!("{v}"))
                .unwrap_or_else(|| format!("{default}"))
                .into(),
        },
        PluginUiWidget::Slider {
            key,
            label,
            default,
            ..
        } => PluginUiWidgetProps::TextDisplay {
            key: key.clone().into(),
            label: label.clone().into(),
            value: values
                .get(key)
                .and_then(|v| v.as_f64())
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| format!("{default:.2}"))
                .into(),
        },
        PluginUiWidget::TextInput {
            key,
            label,
            default,
            ..
        } => PluginUiWidgetProps::TextDisplay {
            key: key.clone().into(),
            label: label.clone().into(),
            value: values
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or(default)
                .to_string()
                .into(),
        },
        PluginUiWidget::Select {
            key,
            label,
            default,
            ..
        } => PluginUiWidgetProps::TextDisplay {
            key: key.clone().into(),
            label: label.clone().into(),
            value: values
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or(default)
                .to_string()
                .into(),
        },
        PluginUiWidget::Color {
            key,
            label,
            default,
        } => PluginUiWidgetProps::TextDisplay {
            key: key.clone().into(),
            label: label.clone().into(),
            value: values
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or(default)
                .to_string()
                .into(),
        },
        PluginUiWidget::Divider => PluginUiWidgetProps::Divider,
        PluginUiWidget::Row { children } => PluginUiWidgetProps::Row {
            children: children.iter().map(|c| convert_widget(c, values)).collect(),
        },
        PluginUiWidget::Section {
            title, children, ..
        } => PluginUiWidgetProps::Section {
            title: title.clone().into(),
            children: children.iter().map(|c| convert_widget(c, values)).collect(),
        },
    }
}

impl Editor {
    #[allow(dead_code)]
    pub(crate) fn toggle_plugin_panel(&mut self, panel_id: &str, cx: &mut Context<Self>) {
        if !self.plugin_ui.open_panels.remove(panel_id) {
            self.plugin_ui.open_panels.insert(panel_id.to_string());
        }
        cx.notify();
    }

    pub(crate) fn dispatch_plugin_ui_event(
        &mut self,
        handler_id: &str,
        event: serde_json::Value,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if self.plugin_ui.is_busy(handler_id) {
            return;
        }
        let snapshot = build_session_snapshot(&self.session, true);
        let worker = Arc::clone(&self.ai.python_worker);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel_flag);
        let hid = handler_id.to_string();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let res = worker
                .execute_ui_event(&hid, event, snapshot, Some(worker_cancel), |_| {})
                .map_err(|err| match err {
                    PluginError::Cancelled => "Cancelled".to_string(),
                    other => other.to_string(),
                });
            let _ = tx.send(res);
        });
        self.plugin_ui.jobs.push(UiEventJob {
            handler_id: handler_id.to_string(),
            cancel_flag,
            receiver: rx,
        });
        self.ensure_plugin_ui_pump(window, cx);
    }

    fn ensure_plugin_ui_pump(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if self.plugin_ui.pump {
            return;
        }
        self.plugin_ui.pump = true;
        if let Some(window) = window {
            cx.spawn_in(window, async move |this, async_cx| {
                loop {
                    async_cx
                        .background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    let stop = this
                        .update(async_cx, |this, cx| {
                            this.poll_plugin_ui(cx);
                            if this.plugin_ui.jobs.is_empty() {
                                this.plugin_ui.pump = false;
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
        } else {
            cx.spawn(async move |this, async_cx| {
                loop {
                    async_cx
                        .background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    let stop = this
                        .update(async_cx, |this, cx| {
                            this.poll_plugin_ui(cx);
                            if this.plugin_ui.jobs.is_empty() {
                                this.plugin_ui.pump = false;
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
    }

    fn poll_plugin_ui(&mut self, cx: &mut Context<Self>) {
        let mut remaining = Vec::new();
        for job in std::mem::take(&mut self.plugin_ui.jobs) {
            match job.receiver.try_recv() {
                Ok(Ok(res)) => {
                    if !res.commands.is_empty()
                        && let Err(err) = super::plugin_scripts::apply_plugin_commands(
                            self,
                            &job.handler_id,
                            &res.commands,
                            cx,
                        )
                    {
                        self.show_toast(SnackbarKind::Error, err, cx);
                    }
                    if let Some(toast) = res.outputs.get("toast").and_then(|v| v.as_object())
                        && let Some(msg) = toast.get("message").and_then(|v| v.as_str())
                    {
                        let kind = match toast.get("kind").and_then(|v| v.as_str()).unwrap_or("info") {
                            "success" => SnackbarKind::Success,
                            "warning" => SnackbarKind::Warning,
                            "error" => SnackbarKind::Error,
                            _ => SnackbarKind::Info,
                        };
                        self.show_toast(kind, msg.to_string(), cx);
                    }
                    if let Some(panel_id) = res.outputs.get("open_panel").and_then(|v| v.as_str()) {
                        self.plugin_ui.open_panels.insert(panel_id.to_string());
                    }
                    if let Some(modal_id) = res.outputs.get("open_modal").and_then(|v| v.as_str()) {
                        self.plugin_ui.active_modal = Some(modal_id.to_string());
                    }
                    if res.outputs.get("close_modal").and_then(|v| v.as_bool()) == Some(true) {
                        self.plugin_ui.active_modal = None;
                    }
                    if let Some(raw_widgets) = res.outputs.get("update_widgets")
                        && let Ok(parsed) =
                            serde_json::from_value::<Vec<PluginUiWidget>>(raw_widgets.clone())
                    {
                        self.plugin_ui
                            .dynamic_panel_widgets
                            .insert(job.handler_id.clone(), parsed);
                    }
                    cx.notify();
                }
                Ok(Err(err)) => {
                    if err != "Cancelled" {
                        self.show_toast(
                            SnackbarKind::Error,
                            format!("UI add-on `{}` failed: {err}", job.handler_id),
                            cx,
                        );
                    }
                }
                Err(TryRecvError::Empty) => remaining.push(job),
                Err(TryRecvError::Disconnected) => {}
            }
        }
        self.plugin_ui.jobs = remaining;
    }

    pub(crate) fn plugin_ui_overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let open_ids: Vec<String> = self.plugin_ui.open_panels.iter().cloned().collect();
        for panel_id in open_ids {
            let Some(schema) = self
                .ai
                .plugin_ui
                .panels
                .iter()
                .find(|p| p.id == panel_id)
                .cloned()
            else {
                continue;
            };
            let values = self
                .plugin_ui
                .panel_values
                .get(&panel_id)
                .cloned()
                .unwrap_or_default();
            let raw_widgets = self
                .plugin_ui
                .dynamic_panel_widgets
                .get(&panel_id)
                .cloned()
                .unwrap_or_else(|| schema.widgets.clone());
            let widgets: Vec<PluginUiWidgetProps> = raw_widgets
                .iter()
                .map(|w| convert_widget(w, &values))
                .collect();
            let busy = self.plugin_ui.is_busy(&panel_id);
            let entity = cx.entity();
            let pid = panel_id.clone();
            let on_event: gpui_duckx::PluginUiEventCallback =
                std::rc::Rc::new(move |ev, window, cx| {
                    let pid = pid.clone();
                    let _ = entity.update(cx, |this, cx| {
                        this.handle_plugin_panel_event(&pid, ev, window, cx);
                    });
                });
            let panel = gpui_duckx::plugin_floating_panel(
                gpui_duckx::PluginFloatingPanelProps {
                    id: schema.id.into(),
                    title: schema.title.into(),
                    icon: schema.icon.into(),
                    width: schema.width,
                    widgets,
                    busy,
                    on_event,
                },
                cx,
            );
            out.push(panel);
        }
        if let Some(modal_id) = self.plugin_ui.active_modal.clone()
            && let Some(schema) = self
                .ai
                .plugin_ui
                .modals
                .iter()
                .find(|m| m.id == modal_id)
                .cloned()
        {
            let widgets: Vec<PluginUiWidgetProps> = schema
                .widgets
                .iter()
                .map(|w| convert_widget(w, &self.plugin_ui.modal_values))
                .collect();
            let busy = self.plugin_ui.is_busy(&modal_id);
            let entity = cx.entity();
            let mid = modal_id.clone();
            let on_event: gpui_duckx::PluginUiEventCallback =
                std::rc::Rc::new(move |ev, window, cx| {
                    let mid = mid.clone();
                    let _ = entity.update(cx, |this, cx| match ev {
                        PluginUiEvent::Cancel | PluginUiEvent::Close => {
                            this.plugin_ui.active_modal = None;
                            cx.notify();
                        }
                        PluginUiEvent::Confirm => {
                            let values = this.plugin_ui.modal_values.clone();
                            this.dispatch_plugin_ui_event(
                                &mid,
                                serde_json::json!({ "action_id": "confirm", "values": values }),
                                Some(window),
                                cx,
                            );
                        }
                        PluginUiEvent::ToggleChanged { key, value } => {
                            this.plugin_ui
                                .modal_values
                                .insert(key.to_string(), serde_json::json!(value));
                            cx.notify();
                        }
                        PluginUiEvent::ActionClicked { action_id } => {
                            let values = this.plugin_ui.modal_values.clone();
                            this.dispatch_plugin_ui_event(
                                &mid,
                                serde_json::json!({ "action_id": action_id.to_string(), "values": values }),
                                Some(window),
                                cx,
                            );
                        }
                    });
                });
            let modal = gpui_duckx::plugin_form_modal(
                gpui_duckx::PluginFormModalProps {
                    id: schema.id.into(),
                    title: schema.title.into(),
                    width: schema.width,
                    confirm_label: schema.confirm_label.into(),
                    cancel_label: schema.cancel_label.into(),
                    widgets,
                    busy,
                    on_event,
                },
                cx,
            );
            out.push(modal);
        }
        out
    }

    pub(crate) fn handle_plugin_panel_event(
        &mut self,
        panel_id: &str,
        event: PluginUiEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PluginUiEvent::Close => {
                self.plugin_ui.open_panels.remove(panel_id);
                cx.notify();
            }
            PluginUiEvent::ToggleChanged { key, value } => {
                self.plugin_ui
                    .panel_values
                    .entry(panel_id.to_string())
                    .or_default()
                    .insert(key.to_string(), serde_json::json!(value));
                cx.notify();
            }
            PluginUiEvent::ActionClicked { action_id } => {
                let values = self
                    .plugin_ui
                    .panel_values
                    .get(panel_id)
                    .cloned()
                    .unwrap_or_default();
                let payload = serde_json::json!({
                    "action_id": action_id.to_string(),
                    "values": values,
                });
                self.dispatch_plugin_ui_event(panel_id, payload, Some(window), cx);
            }
            PluginUiEvent::Confirm | PluginUiEvent::Cancel => {}
        }
    }
}
