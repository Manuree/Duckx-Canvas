//! Desktop runtime for custom file-format plugins (`duckx.Importer` / `duckx.Exporter`, Task 10).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use duckx_core::build_session_snapshot;
use duckx_services::plugins::{
    ImportPluginResult, PluginError, PluginExporterSchema, PluginImporterSchema,
    find_exporter_for_path, find_importer_for_path, run_exporter, run_importer,
};
use gpui::{Context, Window};
use gpui_duckx::SnackbarKind;

use super::Editor;
use crate::tasks::{TaskId, TaskKind, TaskStart};

enum IoPluginJobKind {
    Import {
        receiver: mpsc::Receiver<Result<ImportPluginResult, String>>,
    },
    Export {
        out_path: PathBuf,
        receiver: mpsc::Receiver<Result<serde_json::Value, String>>,
    },
}

struct IoPluginJob {
    task_id: TaskId,
    title: String,
    cancel_flag: Arc<AtomicBool>,
    kind: IoPluginJobKind,
}

#[derive(Default)]
pub(crate) struct PluginIoRuntime {
    jobs: Vec<IoPluginJob>,
    pump: bool,
}

impl PluginIoRuntime {
    pub(crate) fn reset(&mut self) {
        for job in self.jobs.drain(..) {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.pump = false;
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

impl Editor {
    pub(crate) fn matching_plugin_importer(&self, path: &std::path::Path) -> Option<PluginImporterSchema> {
        find_importer_for_path(&self.ai.plugin_importers, path).cloned()
    }

    #[allow(dead_code)]
    pub(crate) fn matching_plugin_exporter(&self, path: &std::path::Path) -> Option<PluginExporterSchema> {
        find_exporter_for_path(&self.ai.plugin_exporters, path).cloned()
    }

    /// Runs an enabled `duckx.Importer` asynchronously on a dropped/opened file.
    pub(crate) fn start_plugin_import(
        &mut self,
        file_path: PathBuf,
        importer: PluginImporterSchema,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let title = importer.title.clone();
        let snapshot = build_session_snapshot(&self.session, true);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (task_id, cancel_flag) = self.tasks.start_with_icon(
            TaskStart {
                kind: TaskKind::ImageImport,
                icon: "file-import",
                title: title.clone(),
                detail: Some(
                    file_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file")
                        .to_string(),
                ),
                progress: None,
                cancellable: true,
            },
            cancel_flag,
        );
        let worker = Arc::clone(&self.ai.python_worker);
        let worker_cancel = Arc::clone(&cancel_flag);
        let importer_id = importer.id.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let res = run_importer(
                &worker,
                &importer_id,
                &file_path,
                snapshot,
                serde_json::json!({}),
                Some(worker_cancel),
                |_| {},
            )
            .map_err(|err| match err {
                PluginError::Cancelled => "Cancelled".to_string(),
                other => other.to_string(),
            });
            let _ = tx.send(res);
        });
        self.plugin_io.jobs.push(IoPluginJob {
            task_id,
            title,
            cancel_flag,
            kind: IoPluginJobKind::Import { receiver: rx },
        });
        self.ensure_plugin_io_pump(window, cx);
    }

    /// Runs an enabled `duckx.Exporter` asynchronously to write `out_path`.
    #[allow(dead_code)]
    pub(crate) fn start_plugin_export(
        &mut self,
        out_path: PathBuf,
        exporter: PluginExporterSchema,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let title = exporter.title.clone();
        let snapshot = build_session_snapshot(&self.session, true);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (task_id, cancel_flag) = self.tasks.start_with_icon(
            TaskStart {
                kind: TaskKind::DocumentIo,
                icon: "file-export",
                title: title.clone(),
                detail: Some(
                    out_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("export")
                        .to_string(),
                ),
                progress: None,
                cancellable: true,
            },
            cancel_flag,
        );
        let worker = Arc::clone(&self.ai.python_worker);
        let worker_cancel = Arc::clone(&cancel_flag);
        let exporter_id = exporter.id.clone();
        let out_clone = out_path.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let res = run_exporter(
                &worker,
                &exporter_id,
                &out_clone,
                snapshot,
                None,
                serde_json::json!({}),
                Some(worker_cancel),
                |_| {},
            )
            .map_err(|err| match err {
                PluginError::Cancelled => "Cancelled".to_string(),
                other => other.to_string(),
            });
            let _ = tx.send(res);
        });
        self.plugin_io.jobs.push(IoPluginJob {
            task_id,
            title,
            cancel_flag,
            kind: IoPluginJobKind::Export {
                out_path,
                receiver: rx,
            },
        });
        self.ensure_plugin_io_pump(window, cx);
    }

    fn ensure_plugin_io_pump(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if self.plugin_io.pump {
            return;
        }
        self.plugin_io.pump = true;
        if let Some(window) = window {
            cx.spawn_in(window, async move |this, async_cx| {
                loop {
                    async_cx
                        .background_executor()
                        .timer(Duration::from_millis(60))
                        .await;
                    let stop = this
                        .update(async_cx, |this, cx| {
                            this.poll_plugin_io(cx);
                            if this.plugin_io.jobs.is_empty() {
                                this.plugin_io.pump = false;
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
                        .timer(Duration::from_millis(60))
                        .await;
                    let stop = this
                        .update(async_cx, |this, cx| {
                            this.poll_plugin_io(cx);
                            if this.plugin_io.jobs.is_empty() {
                                this.plugin_io.pump = false;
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

    fn poll_plugin_io(&mut self, cx: &mut Context<Self>) {
        let mut remaining = Vec::new();
        for job in std::mem::take(&mut self.plugin_io.jobs) {
            match job.kind {
                IoPluginJobKind::Import { receiver } => match receiver.try_recv() {
                    Ok(Ok(res)) => {
                        if !res.commands.is_empty()
                            && let Err(err) = super::plugin_scripts::apply_plugin_commands(
                                self,
                                &job.title,
                                &res.commands,
                                cx,
                            )
                        {
                            self.tasks.fail(job.task_id, err.clone());
                            self.show_toast(SnackbarKind::Error, err, cx);
                        } else {
                            let msg = format!("{}: imported", job.title);
                            self.tasks.complete(job.task_id, Some(msg.clone()));
                            self.show_toast(SnackbarKind::Success, msg, cx);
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
                    Err(TryRecvError::Empty) => remaining.push(IoPluginJob {
                        task_id: job.task_id,
                        title: job.title,
                        cancel_flag: job.cancel_flag,
                        kind: IoPluginJobKind::Import { receiver },
                    }),
                    Err(TryRecvError::Disconnected) => {
                        self.tasks.fail(job.task_id, "Importer disconnected".to_string());
                    }
                },
                IoPluginJobKind::Export { out_path, receiver } => match receiver.try_recv() {
                    Ok(Ok(_)) => {
                        let msg = format!(
                            "Exported {}",
                            out_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("file")
                        );
                        self.tasks.complete(job.task_id, Some(msg.clone()));
                        self.show_toast(SnackbarKind::Success, msg, cx);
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
                    Err(TryRecvError::Empty) => remaining.push(IoPluginJob {
                        task_id: job.task_id,
                        title: job.title,
                        cancel_flag: job.cancel_flag,
                        kind: IoPluginJobKind::Export { out_path, receiver },
                    }),
                    Err(TryRecvError::Disconnected) => {
                        self.tasks.fail(job.task_id, "Exporter disconnected".to_string());
                    }
                },
            }
        }
        self.plugin_io.jobs = remaining;
    }
}
