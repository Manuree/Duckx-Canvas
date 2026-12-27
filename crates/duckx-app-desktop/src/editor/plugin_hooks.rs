//! Desktop runtime for `addon.on_event(...)` `SessionEvent` hooks (Task 8).
//!
//! Automatically keeps `Session::set_event_recording(false)` (zero overhead) whenever no event
//! hooks are registered. When hooks exist, drains session events on each frame, debounces via
//! [`duckx_services::plugins::EventHookDispatcher`], executes ready hooks asynchronously on the
//! shared warm [`duckx_services::plugins::SharedPythonWorker`], and applies any emitted
//! `Command`s inside a re-entrancy guard under `FsPolicy::Disabled` so hooks never loop.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use duckx_core::build_session_snapshot;
use duckx_services::plugins::{EventHookDispatcher, PluginError, ScriptExecResult};
use gpui::{Context, Window};
use gpui_duckx::SnackbarKind;

use super::Editor;

struct PluginHookJob {
    hook_id: String,
    cancel_flag: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<ScriptExecResult, String>>,
}

#[derive(Default)]
pub(crate) struct PluginHooksRuntime {
    dispatcher: EventHookDispatcher,
    inflight: Vec<PluginHookJob>,
    pump: bool,
}

impl PluginHooksRuntime {
    pub(crate) fn reset(&mut self) {
        for job in self.inflight.drain(..) {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.dispatcher.reset_pending();
        self.pump = false;
    }

    pub(crate) fn is_hook_running(&self, hook_id: &str) -> bool {
        self.inflight.iter().any(|j| j.hook_id == hook_id)
    }
}

impl Editor {
    /// Syncs hook subscriptions with `self.ai.plugin_event_hooks`, drains recorded session events,
    /// and dispatches ready debounced hook batches on background threads.
    pub(crate) fn sync_plugin_event_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_hooks.dispatcher.hooks() != self.ai.plugin_event_hooks.as_slice() {
            self.plugin_hooks
                .dispatcher
                .set_hooks(self.ai.plugin_event_hooks.clone());
        }
        let has_hooks = self.plugin_hooks.dispatcher.has_hooks();
        if self.session.event_recording() != has_hooks {
            self.session.set_event_recording(has_hooks);
        }
        if !has_hooks {
            return;
        }
        let raw_events = self.session.drain_events();
        if !raw_events.is_empty() && !self.plugin_hooks.dispatcher.is_suppressed() {
            let doc = self.session.document();
            let dtos: Vec<duckx_core::SessionEventDto> =
                raw_events.iter().map(|ev| ev.to_dto(doc)).collect();
            self.plugin_hooks.dispatcher.push_events(&dtos, Instant::now());
        }
        let ready = self.plugin_hooks.dispatcher.take_ready(Instant::now());
        for batch in ready {
            if self.plugin_hooks.is_hook_running(&batch.hook_id) {
                continue;
            }
            let snapshot = build_session_snapshot(&self.session, true);
            let worker = Arc::clone(&self.ai.python_worker);
            let cancel_flag = Arc::new(AtomicBool::new(false));
            let worker_cancel = Arc::clone(&cancel_flag);
            let hook_id = batch.hook_id.clone();
            let events = batch.events;
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let res = worker
                    .execute_event_hook(&hook_id, &events, snapshot, Some(worker_cancel), |_| {})
                    .map_err(|err| match err {
                        PluginError::Cancelled => "Cancelled".to_string(),
                        other => other.to_string(),
                    });
                let _ = tx.send(res);
            });
            self.plugin_hooks.inflight.push(PluginHookJob {
                hook_id: batch.hook_id,
                cancel_flag,
                receiver: rx,
            });
        }
        if !self.plugin_hooks.inflight.is_empty() {
            self.ensure_plugin_hooks_pump(window, cx);
        }
    }

    fn ensure_plugin_hooks_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_hooks.pump {
            return;
        }
        self.plugin_hooks.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let stop = this
                    .update(async_cx, |this, cx| {
                        this.poll_plugin_hooks(cx);
                        if this.plugin_hooks.inflight.is_empty() {
                            this.plugin_hooks.pump = false;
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

    fn poll_plugin_hooks(&mut self, cx: &mut Context<Self>) {
        let mut remaining = Vec::new();
        for job in std::mem::take(&mut self.plugin_hooks.inflight) {
            match job.receiver.try_recv() {
                Ok(Ok(res)) => {
                    if !res.commands.is_empty() {
                        self.plugin_hooks.dispatcher.begin_apply_commands();
                        let label = format!("Hook: {}", job.hook_id);
                        let outcome = super::plugin_scripts::apply_plugin_commands(
                            self,
                            &label,
                            &res.commands,
                            cx,
                        );
                        // Drain any events triggered by our own hook commands while suppressed.
                        let _ = self.session.drain_events();
                        self.plugin_hooks.dispatcher.end_apply_commands();
                        if let Err(err) = outcome {
                            self.show_toast(
                                SnackbarKind::Warning,
                                format!("Event hook `{}` failed: {err}", job.hook_id),
                                cx,
                            );
                        }
                    }
                }
                Ok(Err(err)) => {
                    if err != "Cancelled" {
                        self.show_toast(
                            SnackbarKind::Warning,
                            format!("Event hook `{}` failed: {err}", job.hook_id),
                            cx,
                        );
                    }
                }
                Err(TryRecvError::Empty) => {
                    remaining.push(job);
                }
                Err(TryRecvError::Disconnected) => {}
            }
        }
        self.plugin_hooks.inflight = remaining;
    }
}
