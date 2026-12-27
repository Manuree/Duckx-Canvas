//! Runtime runner for Python add-on `duckx.Script` actions (Task 7: Scripting API).
//!
//! Sends a read-only [`duckx_core::build_session_snapshot`] to the shared warm
//! [`duckx_services::plugins::SharedPythonWorker`], collects any `duckx_core::Command` objects
//! emitted via `ctx.exec(...)`, and applies them atomically on the main thread as a single Undo
//! step under `FsPolicy::NoFs` so scripts cannot read arbitrary host files.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use duckx_core::{Command, FsPolicy, build_session_snapshot};
use duckx_services::plugins::{PluginError, PluginScriptSchema, ScriptExecResult};
use gpui::{Context, Window};
use gpui_duckx::SnackbarKind;

use super::Editor;
use crate::tasks::{TaskId, TaskKind, TaskStart};

struct PluginScriptJob {
    task_id: TaskId,
    script_id: String,
    title: String,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<ScriptExecResult, String>>,
}

#[derive(Default)]
pub(crate) struct PluginScriptRuntime {
    jobs: Vec<PluginScriptJob>,
    pump: bool,
}

impl PluginScriptRuntime {
    pub(crate) fn reset(&mut self) {
        for job in self.jobs.drain(..) {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.pump = false;
    }

    pub(crate) fn is_running(&self, script_id: &str) -> bool {
        self.jobs.iter().any(|j| j.script_id == script_id)
    }

    pub(crate) fn cancel_task(&mut self, task_id: TaskId) {
        self.jobs.retain(|job| {
            if job.task_id == task_id {
                job.cancel_flag.store(true, Ordering::Relaxed);
                false
            } else {
                true
            }
        });
    }
}

/// Deserializes and executes plugin-emitted `duckx_core::Command` JSON objects atomically
/// inside a single undo step under `FsPolicy::NoFs`.
pub(super) fn apply_plugin_commands(
    editor: &mut Editor,
    label: &str,
    raw_commands: &[serde_json::Value],
    cx: &mut Context<Editor>,
) -> Result<usize, String> {
    if raw_commands.is_empty() {
        return Ok(0);
    }
    let mut commands = Vec::with_capacity(raw_commands.len());
    for (idx, raw) in raw_commands.iter().enumerate() {
        let cmd: Command = serde_json::from_value(raw.clone())
            .map_err(|e| format!("Invalid command #{idx} from `{label}`: {e}"))?;
        commands.push(cmd);
    }
    let count = commands.len();
    match editor.session.dispatch_batch_atomic_with_policy(
        commands,
        Some(label.to_string()),
        &FsPolicy::Disabled,
    ) {
        Ok(_) => {
            cx.notify();
            Ok(count)
        }
        Err(err) => Err(err),
    }
}

impl Editor {
    pub(crate) fn run_plugin_script(
        &mut self,
        script_id: &str,
        params: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(schema): Option<PluginScriptSchema> = self
            .ai
            .plugin_scripts
            .iter()
            .find(|s| s.id == script_id)
            .cloned()
        else {
            self.show_toast(
                SnackbarKind::Error,
                format!("Add-on script `{script_id}` is not available"),
                cx,
            );
            return;
        };
        if schema.needs_selection && self.session.selection().is_empty() {
            self.show_toast(
                SnackbarKind::Warning,
                format!("Select at least one object before running `{}`", schema.title),
                cx,
            );
            return;
        }
        if self.plugin_scripts.is_running(&schema.id) {
            return;
        }

        let snapshot = build_session_snapshot(&self.session, schema.full_snapshot);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (task_id, cancel_flag) = self.tasks.start_with_icon(
            TaskStart {
                kind: TaskKind::AiRequest,
                icon: "script",
                title: schema.title.clone(),
                detail: Some("Running add-on script…".to_string()),
                progress: None,
                cancellable: true,
            },
            cancel_flag,
        );
        let worker = Arc::clone(&self.ai.python_worker);
        let worker_cancel = Arc::clone(&cancel_flag);
        let sid = schema.id.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let res = worker
                .execute_script(
                    &sid,
                    snapshot,
                    serde_json::json!({}),
                    params,
                    Some(worker_cancel),
                    |_| {},
                )
                .map_err(|err| match err {
                    PluginError::Cancelled => "Cancelled".to_string(),
                    other => other.to_string(),
                });
            let _ = tx.send(res);
        });
        self.plugin_scripts.jobs.push(PluginScriptJob {
            task_id,
            script_id: schema.id,
            title: schema.title,
            cancel_flag,
            receiver: rx,
        });
        self.ensure_plugin_script_pump(window, cx);
    }

    fn ensure_plugin_script_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_scripts.pump {
            return;
        }
        self.plugin_scripts.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let stop = this
                    .update(async_cx, |this, cx| {
                        this.poll_plugin_scripts(cx);
                        if this.plugin_scripts.jobs.is_empty() {
                            this.plugin_scripts.pump = false;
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

    fn poll_plugin_scripts(&mut self, cx: &mut Context<Self>) {
        let mut remaining = Vec::new();
        for job in std::mem::take(&mut self.plugin_scripts.jobs) {
            match job.receiver.try_recv() {
                Ok(Ok(res)) => {
                    match apply_plugin_commands(self, &job.title, &res.commands, cx) {
                        Ok(count) => {
                            let msg = if count > 0 {
                                format!("{}: applied {count} command(s)", job.title)
                            } else if let Some(m) = res.outputs.get("message").and_then(|v| v.as_str()) {
                                format!("{}: {m}", job.title)
                            } else {
                                format!("{}: finished", job.title)
                            };
                            self.tasks.complete(job.task_id, Some(msg.clone()));
                            self.show_toast(SnackbarKind::Success, msg, cx);
                        }
                        Err(err) => {
                            self.tasks.fail(job.task_id, err.clone());
                            self.show_toast(SnackbarKind::Error, err, cx);
                        }
                    }
                }
                Ok(Err(err)) => {
                    if err == "Cancelled" {
                        self.tasks.mark_cancelled(job.task_id, None);
                    } else {
                        self.tasks.fail(job.task_id, err.clone());
                        self.show_toast(
                            SnackbarKind::Error,
                            format!("{} failed: {err}", job.title),
                            cx,
                        );
                    }
                }
                Err(TryRecvError::Empty) => {
                    remaining.push(job);
                }
                Err(TryRecvError::Disconnected) => {
                    self.tasks
                        .fail(job.task_id, "Script worker disconnected".to_string());
                }
            }
        }
        self.plugin_scripts.jobs = remaining;
    }
}
