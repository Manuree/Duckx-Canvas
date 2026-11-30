//! In-app update flow: background startup check, the title-bar Update button, Settings →
//! About, and the `UpdateModal` download / install / restart steps.
//!
//! The headless work lives in `crate::updater`; this file only moves results onto the editor.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use gpui::{AnyElement, Context, IntoElement, SharedString, Window};
use gpui_duckx::{
    Button, Density, SettingsAboutProps, Theme, UpdateModal, UpdateModalPhase, UpdateStatusTone,
};

use super::Editor;
use crate::file_ops::PendingDocumentAction;
use crate::updater::{self, ApplyError, ApplyProgress, CheckOutcome, Installed, ReleaseInfo};

const PUMP_INTERVAL: Duration = Duration::from_millis(80);

enum ApplyMessage {
    Progress(ApplyProgress),
    Done(Result<Installed, ApplyError>),
}

/// Update UI state, grouped off `Editor` (no document coupling, so nothing to reset on
/// document changes).
pub(crate) struct UpdateUiState {
    /// A release check is running.
    checking: bool,
    /// The running check was started from Settings → About; report its result there.
    manual_check: bool,
    /// Newest release, when it is newer than this build. Shows the title-bar button.
    available: Option<ReleaseInfo>,
    pub(crate) modal_open: bool,
    phase: UpdateModalPhase,
    /// Status line for Settings → About after a manual check.
    about_status: Option<(UpdateStatusTone, SharedString)>,
    persisted: updater::UpdateState,
    apply_rx: Option<Receiver<ApplyMessage>>,
    /// Executable to relaunch once the install finished.
    installed_exe: Option<PathBuf>,
    /// Indeterminate progress animation phase, advanced by the apply pump.
    anim: f32,
}

impl UpdateUiState {
    pub(crate) fn load() -> Self {
        Self {
            checking: false,
            manual_check: false,
            available: None,
            modal_open: false,
            phase: UpdateModalPhase::Available,
            about_status: None,
            persisted: updater::load_state(),
            apply_rx: None,
            installed_exe: None,
            anim: 0.0,
        }
    }

    /// Closes the modal unless a download or install is running.
    pub(crate) fn close_modal(&mut self) {
        if !self.phase.is_busy() {
            self.modal_open = false;
        }
    }

    pub(crate) fn about_props(&self) -> SettingsAboutProps {
        SettingsAboutProps {
            app_name: "Duckx Canvas".into(),
            version: updater::CURRENT_VERSION.into(),
            description: "A fast, native node-based canvas for AI workflows, built in Rust.".into(),
            author: "Made by Kanong (@Manuree)".into(),
            repo_url: updater::REPO_URL.into(),
            checking: self.checking,
            update_available: self
                .available
                .as_ref()
                .map(|info| info.version_label().into()),
            status: self.about_status.clone(),
            last_checked: self.persisted.last_checked_label().map(Into::into),
        }
    }
}

fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    format!("{:.1} MB", bytes as f64 / MB)
}

impl Editor {
    /// Startup: non-blocking check unless `DUCKX_NO_UPDATE_CHECK` is set.
    pub(crate) fn start_startup_update_check(&mut self, cx: &mut Context<Self>) {
        if std::env::var_os(updater::DISABLE_STARTUP_CHECK_ENV).is_some() {
            return;
        }
        cx.background_executor()
            .spawn(async { updater::cleanup_stale_staging() })
            .detach();
        self.start_update_check(false, cx);
    }

    fn start_update_check(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.update.checking {
            self.update.manual_check |= manual;
            return;
        }
        self.update.checking = true;
        self.update.manual_check = manual;
        if manual {
            self.update.about_status = None;
        }
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async { updater::check_for_update() })
                .await;
            let _ = this.update(cx, |this, cx| this.finish_update_check(outcome, cx));
        })
        .detach();
        cx.notify();
    }

    fn finish_update_check(
        &mut self,
        outcome: Result<CheckOutcome, String>,
        cx: &mut Context<Self>,
    ) {
        let manual = std::mem::take(&mut self.update.manual_check);
        self.update.checking = false;
        match outcome {
            Ok(outcome) => {
                self.update.persisted.last_checked_unix = Some(updater::unix_now());
                let state = self.update.persisted.clone();
                cx.background_executor()
                    .spawn(async move { updater::save_state(&state) })
                    .detach();
                match outcome {
                    CheckOutcome::Available(info) => {
                        log::info!("update: {} is available", info.version_label());
                        let changed = self
                            .update
                            .available
                            .as_ref()
                            .is_none_or(|known| known.version != info.version);
                        self.update.available = Some(info);
                        if changed && !self.update.phase.is_busy() {
                            self.update.phase = UpdateModalPhase::Available;
                        }
                        self.update.about_status = None;
                        if manual {
                            self.open_update_modal(cx);
                        }
                    }
                    CheckOutcome::UpToDate(info) => {
                        if !self.update.phase.is_busy() {
                            self.update.available = None;
                        }
                        if manual {
                            self.update.about_status = Some((
                                UpdateStatusTone::Success,
                                format!(
                                    "You're up to date (latest release {})",
                                    info.version_label()
                                )
                                .into(),
                            ));
                        }
                    }
                }
            }
            Err(err) => {
                log::warn!("update check failed: {err}");
                if manual {
                    self.update.about_status = Some((UpdateStatusTone::Error, err.into()));
                }
            }
        }
        cx.notify();
    }

    /// Settings → About Update button.
    pub(crate) fn about_update_clicked(&mut self, cx: &mut Context<Self>) {
        if self.update.available.is_some() {
            self.open_update_modal(cx);
        } else {
            self.start_update_check(true, cx);
        }
    }

    pub(crate) fn open_update_modal(&mut self, cx: &mut Context<Self>) {
        if self.update.available.is_none() {
            return;
        }
        if matches!(self.update.phase, UpdateModalPhase::Error(_)) {
            self.update.phase = UpdateModalPhase::Available;
        }
        self.update.modal_open = true;
        cx.notify();
    }

    /// UpdateModal primary button.
    fn update_primary_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.update.phase.clone() {
            UpdateModalPhase::Available | UpdateModalPhase::Error(_) => {
                self.start_update_apply(window, cx)
            }
            UpdateModalPhase::RestartRequired => self.restart_for_update(window, cx),
            UpdateModalPhase::Manual { .. } => {
                let url = self
                    .update
                    .available
                    .as_ref()
                    .map(|info| info.html_url.clone())
                    .unwrap_or_else(|| updater::LATEST_RELEASE_PAGE.to_string());
                cx.open_url(&url);
                self.update.modal_open = false;
                cx.notify();
            }
            UpdateModalPhase::Downloading { .. } | UpdateModalPhase::Installing => {}
        }
    }

    fn start_update_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = self.update.available.clone() else {
            return;
        };
        if info.asset.is_none() {
            self.update.phase = UpdateModalPhase::Manual {
                reason: "This release has no download for your platform.".into(),
            };
            cx.notify();
            return;
        }
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let progress_tx = tx.clone();
            let result = updater::apply_update(&info, |progress| {
                let _ = progress_tx.send(ApplyMessage::Progress(progress));
            });
            let _ = tx.send(ApplyMessage::Done(result));
        });
        self.update.apply_rx = Some(rx);
        self.update.phase = UpdateModalPhase::Downloading {
            progress: None,
            detail: None,
        };
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(PUMP_INTERVAL).await;
                let Ok(done) =
                    this.update_in(cx, |this, window, cx| this.pump_update_apply(window, cx))
                else {
                    break;
                };
                if done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Drains apply messages. Returns `true` once the worker finished.
    fn pump_update_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(rx) = self.update.apply_rx.take() else {
            return true;
        };
        self.update.anim = (self.update.anim + 0.035) % 1.0;
        let mut finished = None;
        loop {
            match rx.try_recv() {
                Ok(ApplyMessage::Progress(progress)) => {
                    self.update.phase = match progress {
                        ApplyProgress::Downloading { downloaded, total } => {
                            UpdateModalPhase::Downloading {
                                progress: progress.fraction(),
                                detail: Some(
                                    match total {
                                        Some(total) => format!(
                                            "{} / {}",
                                            format_bytes(downloaded),
                                            format_bytes(total)
                                        ),
                                        None => format_bytes(downloaded),
                                    }
                                    .into(),
                                ),
                            }
                        }
                        ApplyProgress::Installing => UpdateModalPhase::Installing,
                    };
                }
                Ok(ApplyMessage::Done(result)) => {
                    finished = Some(result);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = Some(Err(ApplyError::Failed(
                        "The update stopped unexpectedly.".into(),
                    )));
                    break;
                }
            }
        }
        let Some(result) = finished else {
            self.update.apply_rx = Some(rx);
            cx.notify();
            return false;
        };
        match result {
            Ok(installed) => {
                log::info!("update: installed v{}", installed.version);
                self.update.installed_exe = Some(installed.relaunch_exe);
                self.update.phase = UpdateModalPhase::RestartRequired;
                self.update.modal_open = true;
                self.restart_for_update(window, cx);
            }
            Err(ApplyError::NeedsManualInstall) => {
                self.update.phase = UpdateModalPhase::Manual {
                    reason: ApplyError::NeedsManualInstall.to_string().into(),
                };
            }
            Err(ApplyError::Failed(message)) => {
                log::warn!("update failed: {message}");
                self.update.phase = UpdateModalPhase::Error(message.into());
            }
        }
        cx.notify();
        true
    }

    /// Relaunches the new build. Asks to save first when the document has unsaved changes;
    /// Cancel keeps the app open with the modal on "Restart Now".
    fn restart_for_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(exe) = self.update.installed_exe.clone() else {
            return;
        };
        self.request_document_action(PendingDocumentAction::RestartForUpdate(exe), window, cx);
    }

    /// Final step after the document is saved or discarded.
    pub(crate) fn relaunch_after_update(&mut self, exe: PathBuf, cx: &mut Context<Self>) -> bool {
        match updater::relaunch(&exe) {
            Ok(()) => true,
            Err(err) => {
                self.update.phase =
                    UpdateModalPhase::Error(format!("Could not restart: {err}").into());
                self.update.modal_open = true;
                cx.notify();
                false
            }
        }
    }

    /// Title-bar Update button, shown only while a newer release is known.
    pub(crate) fn update_title_button(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let info = self.update.available.as_ref()?;
        let label = match &self.update.phase {
            UpdateModalPhase::Downloading {
                progress: Some(p), ..
            } => format!("Updating {:.0}%", p * 100.0),
            UpdateModalPhase::Downloading { .. } | UpdateModalPhase::Installing => {
                "Updating…".to_string()
            }
            UpdateModalPhase::RestartRequired => "Restart".to_string(),
            _ => "Update".to_string(),
        };
        let view = cx.entity();
        Some(
            Button::new(label)
                .id("titlebar-update")
                .icon("download")
                .small()
                .primary()
                .tooltip(format!("Update to {}", info.version_label()))
                .on_click(move |_, cx| {
                    view.update(cx, |this, cx| this.open_update_modal(cx));
                })
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }

    pub(crate) fn update_modal_overlay(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.update.modal_open {
            return None;
        }
        let info = self.update.available.as_ref()?;
        let mut modal = UpdateModal::new(
            updater::CURRENT_VERSION,
            info.version_label(),
            info.notes.clone(),
        )
        .phase(self.update.phase.clone())
        .anim(self.update.anim)
        .on_cancel({
            let view = cx.entity();
            move |_, cx| {
                view.update(cx, |this, cx| {
                    this.update.close_modal();
                    cx.notify();
                });
            }
        })
        .on_update({
            let view = cx.entity();
            move |window, cx| {
                view.update(cx, |this, cx| this.update_primary_clicked(window, cx));
            }
        })
        .theme(theme.clone())
        .density(density);
        if let Some(date) = info.published_date() {
            modal = modal.published(date);
        }
        Some(modal.into_any_element())
    }
}
