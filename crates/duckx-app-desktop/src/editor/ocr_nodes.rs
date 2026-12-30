//! Manual-run async OCR runner for [`NodeKind::ImageToText`] nodes.
//!
//! Integrates with `ProcessManager` (`self.tasks`) and reuses
//! [`duckx_services::ocr::run_ocr_with_options`] across `OpenThai 2.2`,
//! `PP-OCRv6 Tiny`, legacy `ocrs`, and configured AI Vision providers.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use duckx_core::{
    ImageInputSource, NodeParams, ObjectId, OcrNodeEngine, OcrNodeOutputMode, Payload,
    SetOcrNodeOutput, SocketKey,
};
use duckx_render::{NodeEvalSnapshot, encode_decoded_asset, eval_snapshot_blocking};
use duckx_services::ai::{ModelTarget, OcrOutputMode};
use duckx_services::ocr::{OcrOptions, OcrOutcome, run_ocr_with_options};
use gpui::{Context, Window};
use gpui_duckx::SnackbarKind;

use super::Editor;
use crate::tasks::{TaskId, TaskKind, TaskStart};

struct OcrNodeJob {
    task_id: TaskId,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<OcrOutcome, String>>,
    status: String,
}

#[derive(Default)]
pub(crate) struct OcrNodesRuntimeState {
    jobs: HashMap<ObjectId, OcrNodeJob>,
    errors: HashMap<ObjectId, String>,
    pump: bool,
}

impl OcrNodesRuntimeState {
    pub(crate) fn is_running(&self, id: ObjectId) -> bool {
        self.jobs.contains_key(&id)
    }

    pub(crate) fn status_for(&self, id: ObjectId) -> Option<&str> {
        self.jobs.get(&id).map(|j| j.status.as_str())
    }

    pub(crate) fn error_for(&self, id: ObjectId) -> Option<&str> {
        self.errors.get(&id).map(String::as_str)
    }

    pub(crate) fn reset(&mut self) {
        for (_, job) in self.jobs.drain() {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.errors.clear();
        self.pump = false;
    }
}

enum OcrInputSource {
    Encoded(Arc<[u8]>),
    FilePath(String),
    Snapshot(Box<NodeEvalSnapshot>),
}

impl Editor {
    pub(crate) fn cancel_ocr_node(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        if let Some(job) = self.ocr_nodes.jobs.remove(&id) {
            job.cancel_flag.store(true, Ordering::Relaxed);
            self.tasks.mark_cancelled(job.task_id, None);
            cx.notify();
        }
    }

    pub(crate) fn run_ocr_node(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ocr_nodes.jobs.contains_key(&id) {
            return;
        }
        let Some(Payload::Node(node)) = self.session.document().object_payload(id) else {
            return;
        };
        let NodeParams::ImageToText(params) = node.params else {
            return;
        };

        let Some((from_obj, from_sock)) = self
            .session
            .document()
            .effective_input(id, SocketKey::IMAGE)
        else {
            self.ocr_nodes
                .errors
                .insert(id, "Connect an image input first".to_string());
            self.show_toast(
                SnackbarKind::Warning,
                "Connect an image input to run OCR",
                cx,
            );
            cx.notify();
            return;
        };

        let target = match params.engine {
            OcrNodeEngine::Auto => self.ai.config.ocr_target(),
            OcrNodeEngine::OpenThaiV2 => ModelTarget::native_openthaiv2(),
            OcrNodeEngine::PpOcrV6 => ModelTarget::native_ppocrv6(),
            OcrNodeEngine::Ocrs => ModelTarget::native_ocrs(),
            OcrNodeEngine::AiVision => ModelTarget::provider(None, None),
        };

        let output_mode = match params.output_mode {
            OcrNodeOutputMode::Plain => OcrOutputMode::PlainText,
            OcrNodeOutputMode::Markdown => OcrOutputMode::Markdown,
        };

        let doc = self.session.document();
        let input_src = match doc.object_payload(from_obj) {
            Some(Payload::Image(img)) if from_sock == SocketKey::IMAGE => {
                let Some(bytes) = doc.asset_bytes(img.asset) else {
                    self.ocr_nodes
                        .errors
                        .insert(id, "Image asset missing".to_string());
                    cx.notify();
                    return;
                };
                OcrInputSource::Encoded(bytes)
            }
            Some(Payload::Node(src_node))
                if from_sock == SocketKey::IMAGE
                    && matches!(src_node.params, NodeParams::ImageInput { .. }) =>
            {
                let NodeParams::ImageInput { source } = &src_node.params else {
                    unreachable!();
                };
                match ImageInputSource::parse(source) {
                    ImageInputSource::Canvas { index, generation } => {
                        let Some(target_id) = doc
                            .iter_objects()
                            .find(|(oid, _)| oid.index() == index && oid.generation() == generation)
                            .map(|(oid, _)| oid)
                        else {
                            self.ocr_nodes
                                .errors
                                .insert(id, "Canvas image not found".to_string());
                            cx.notify();
                            return;
                        };
                        let Some(Payload::Image(img)) = doc.object_payload(target_id) else {
                            self.ocr_nodes
                                .errors
                                .insert(id, "Canvas source is not an image".to_string());
                            cx.notify();
                            return;
                        };
                        let Some(bytes) = doc.asset_bytes(img.asset) else {
                            self.ocr_nodes
                                .errors
                                .insert(id, "Image asset missing".to_string());
                            cx.notify();
                            return;
                        };
                        OcrInputSource::Encoded(bytes)
                    }
                    ImageInputSource::Path(path) => OcrInputSource::FilePath(path),
                    ImageInputSource::Empty => {
                        self.ocr_nodes
                            .errors
                            .insert(id, "Image Input has no source".to_string());
                        cx.notify();
                        return;
                    }
                }
            }
            _ => {
                let bundled_fonts = super::rasterize::collect_bundled_fonts(cx);
                let Some(snap) =
                    NodeEvalSnapshot::capture_for_ocr_with_fonts(doc, id, |_| None, bundled_fonts)
                else {
                    self.ocr_nodes
                        .errors
                        .insert(id, "Could not capture upstream image graph".to_string());
                    cx.notify();
                    return;
                };
                OcrInputSource::Snapshot(Box::new(snap))
            }
        };

        self.ocr_nodes.errors.remove(&id);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (task_id, cancel_flag) = self.tasks.start_with_icon(
            TaskStart {
                kind: TaskKind::AiRequest,
                icon: "text-recognition",
                title: "Image to Text (OCR)".to_string(),
                detail: Some(params.engine.label().to_string()),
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
            let bytes_res: Result<Vec<u8>, String> = match input_src {
                OcrInputSource::Encoded(bytes) => Ok(bytes.to_vec()),
                OcrInputSource::FilePath(path) => {
                    std::fs::read(&path).map_err(|e| format!("Failed to read `{path}`: {e}"))
                }
                OcrInputSource::Snapshot(snap) => {
                    eval_snapshot_blocking(&snap, None).and_then(|img| encode_decoded_asset(&img))
                }
            };
            let res = bytes_res.and_then(|bytes| {
                run_ocr_with_options(
                    &bytes,
                    &target,
                    &config,
                    OcrOptions {
                        output_mode,
                        custom_prompt: None,
                        cancel: Some(&worker_cancel),
                        python_worker: Some(&python_worker),
                    },
                )
            });
            let _ = tx.send(res);
        });

        self.ocr_nodes.jobs.insert(
            id,
            OcrNodeJob {
                task_id,
                cancel_flag,
                receiver: rx,
                status: format!("Running {}…", params.engine.label()),
            },
        );
        self.ensure_ocr_nodes_pump(window, cx);
        self.request_task_pump(cx);
        cx.notify();
    }

    fn ensure_ocr_nodes_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ocr_nodes.pump {
            return;
        }
        self.ocr_nodes.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let keep_going = this
                    .update_in(async_cx, |this, window, cx| {
                        this.poll_ocr_node_jobs(window, cx)
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_ocr_node_jobs(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut finished: Vec<(ObjectId, TaskId, Result<OcrOutcome, String>)> = Vec::new();
        let mut dropped: Vec<(ObjectId, TaskId)> = Vec::new();
        for (&id, job) in &self.ocr_nodes.jobs {
            match job.receiver.try_recv() {
                Ok(res) => finished.push((id, job.task_id, res)),
                Err(TryRecvError::Disconnected) => dropped.push((id, job.task_id)),
                Err(TryRecvError::Empty) => {}
            }
        }
        for (id, task_id) in dropped {
            self.ocr_nodes.jobs.remove(&id);
            self.tasks
                .fail(task_id, "OCR worker disconnected");
        }
        let changed = !finished.is_empty();
        for (id, task_id, res) in finished {
            self.ocr_nodes.jobs.remove(&id);
            match res {
                Ok(outcome) => {
                    self.ocr_nodes.errors.remove(&id);
                    let _ = self.session.exec(SetOcrNodeOutput {
                        id,
                        text: outcome.text,
                    });
                    self.tasks
                        .complete(task_id, Some(outcome.engine));
                }
                Err(err) => {
                    if err.to_ascii_lowercase().contains("cancel") {
                        self.tasks.mark_cancelled(task_id, None);
                    } else {
                        self.ocr_nodes.errors.insert(id, err.clone());
                        self.tasks.fail(task_id, err.clone());
                        self.show_toast(
                            SnackbarKind::Error,
                            format!("OCR failed: {err}"),
                            cx,
                        );
                    }
                }
            }
        }
        if changed {
            cx.notify();
        }
        if self.ocr_nodes.jobs.is_empty() {
            self.ocr_nodes.pump = false;
            false
        } else {
            true
        }
    }
}
