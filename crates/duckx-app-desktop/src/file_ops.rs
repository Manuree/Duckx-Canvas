//! Document persistence lifecycle: async save/open, unsaved-changes prompts,
//! legacy v4 import handling, window close guard, title sync, and crash-recovery autosave.

use std::path::{Path, PathBuf};
use std::time::Duration;

use duckx_core::{
    Document, DuckxSaveSnapshot, LoadedPackage, LoadedView, PackageOrigin, SaveOptions, SavedView,
    ToolKind, Vec2, Viewport, load_duckx_path,
};
use gpui::{AnyElement, Context, IntoElement, PathPromptOptions, SharedString, Window, px};
use gpui_duckx::{
    Density, DialogButton, DialogLevel, Elevation, Frame, ModalBackdrop, ProgressBar,
    RecentDocumentEntry, SnackbarKind, SurfaceKind, Text as UiText, Theme,
};

use crate::editor::{DialogSpec, Editor};
use crate::picker::{PickerOutcome, picker_outcome};
use crate::recovery::{self, RecoveryManifest};
use crate::tasks::TaskKind;

const AUTOSAVE_INTERVAL_SECS: u64 = 30;
const OVERLAY_DELAY_MS: u64 = 120;
pub(crate) const RECOVERY_RECENT_ID: &str = "duckx-recovery://pending";

#[derive(Clone, Debug)]
pub(crate) enum PendingDocumentAction {
    NewDocument,
    OpenFileDialog,
    OpenPath(PathBuf),
    RecoverPending,
    CloseWindow,
    /// Relaunch the freshly installed build at this path, then close.
    RestartForUpdate(PathBuf),
}

#[derive(Clone, Debug)]
pub(crate) enum FileOpKind {
    Confirming,
    Picking,
    Saving {
        label: SharedString,
        show_overlay: bool,
        anim: f32,
    },
    Opening {
        label: SharedString,
        show_overlay: bool,
        anim: f32,
    },
}

impl FileOpKind {
    fn is_saving(&self) -> bool {
        matches!(self, Self::Saving { .. })
    }

    fn visible_progress(&self) -> Option<(&SharedString, f32)> {
        match self {
            Self::Saving {
                label,
                show_overlay: true,
                anim,
            }
            | Self::Opening {
                label,
                show_overlay: true,
                anim,
            } => Some((label, *anim)),
            _ => None,
        }
    }
}

pub(crate) struct DocumentIoState {
    pub(crate) path: Option<PathBuf>,
    pub(crate) legacy_source_path: Option<PathBuf>,
    pub(crate) status: Option<String>,
    pub(crate) file_op: Option<FileOpKind>,
    pub(crate) file_op_seq: u64,
    pub(crate) pending_after_save: Option<PendingDocumentAction>,
    pub(crate) force_closing: bool,
    pub(crate) close_handler_registered: bool,
    pub(crate) last_window_title: String,
    pub(crate) last_autosaved_epoch: u64,
    pub(crate) autosave_in_flight: bool,
    pub(crate) autosave_started: bool,
    pub(crate) initial_path: Option<PathBuf>,
    pub(crate) startup_checked: bool,
}

impl DocumentIoState {
    pub(crate) fn new(initial_path: Option<PathBuf>) -> Self {
        Self {
            path: None,
            legacy_source_path: None,
            status: None,
            file_op: None,
            file_op_seq: 0,
            pending_after_save: None,
            force_closing: false,
            close_handler_registered: false,
            last_window_title: String::new(),
            last_autosaved_epoch: 0,
            autosave_in_flight: false,
            autosave_started: false,
            initial_path,
            startup_checked: false,
        }
    }

    pub(crate) fn reset_for_new_document(&mut self) {
        self.path = None;
        self.legacy_source_path = None;
        self.status = None;
        self.last_autosaved_epoch = 0;
    }
}

impl Editor {
    pub(crate) fn document_title(&self) -> String {
        if let Some(path) = &self.doc_io.path {
            return file_display_name(path);
        }
        if let Some(legacy_path) = &self.doc_io.legacy_source_path {
            return format!("{} (Legacy)", file_display_name(legacy_path));
        }
        "Untitled".to_string()
    }

    pub(crate) fn sync_window_title(&mut self, window: &mut Window) {
        let base = self.document_title();
        let prefix = if self.session.is_dirty() { "*" } else { "" };
        let full = format!("{prefix}{base} — Duckx Canvas");
        if self.doc_io.last_window_title != full {
            window.set_window_title(&full);
            self.doc_io.last_window_title = full;
        }
        self.sync_live_bridge_manifest(&base);
    }

    pub(crate) fn register_close_handler(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc_io.close_handler_registered {
            return;
        }
        self.doc_io.close_handler_registered = true;
        let view = cx.entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |this, cx| this.handle_window_should_close(window, cx))
        });
    }

    fn handle_window_should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.doc_io.force_closing {
            self.themes.flush_overrides();
            return true;
        }
        if self
            .doc_io
            .file_op
            .as_ref()
            .is_some_and(FileOpKind::is_saving)
        {
            self.doc_io.pending_after_save = Some(PendingDocumentAction::CloseWindow);
            return false;
        }
        if self.doc_io.file_op.is_some() {
            return false;
        }
        self.flush_before_save(window, cx);
        if self.session.is_dirty() {
            self.request_document_action(PendingDocumentAction::CloseWindow, window, cx);
            return false;
        }
        self.close_all_pip_overlays(cx);
        self.themes.flush_overrides();
        recovery::clear_recovery();
        true
    }

    pub(crate) fn flush_before_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        self.commit_gesture(window, cx);
        self.sync_all_pip_states_to_document(cx);
    }

    pub(crate) fn open_new_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc_io.file_op.is_some() {
            return;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        self.menu = None;
        self.styles.preset_context_menu = None;
        self.styles.presets_open = false;
        self.picker = None;
        self.stroke_dash_open = None;
        self.text_bar.close_popovers();
        self.chrome.settings_open = false;
        self.chrome.open_doc_modal_open = false;
        self.chrome.refresh_recent_existence();
        self.sync_recovery_entry();
        self.chrome.new_doc_modal_open = true;
        cx.notify();
    }

    pub(crate) fn open_open_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc_io.file_op.is_some() {
            return;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        self.menu = None;
        self.styles.preset_context_menu = None;
        self.styles.presets_open = false;
        self.picker = None;
        self.stroke_dash_open = None;
        self.text_bar.close_popovers();
        self.chrome.settings_open = false;
        self.chrome.new_doc_modal_open = false;
        self.chrome.refresh_recent_existence();
        self.chrome.open_doc_modal_open = true;
        cx.notify();
    }

    pub(crate) fn request_new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chrome.new_doc_modal_open = false;
        self.request_document_action(PendingDocumentAction::NewDocument, window, cx);
    }

    pub(crate) fn request_open_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chrome.open_doc_modal_open = false;
        self.request_document_action(PendingDocumentAction::OpenFileDialog, window, cx);
    }

    pub(crate) fn open_recent_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chrome.new_doc_modal_open = false;
        self.chrome.open_doc_modal_open = false;
        self.request_document_action(PendingDocumentAction::OpenPath(path), window, cx);
    }

    pub(crate) fn open_recent_or_recovery(
        &mut self,
        id: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if id.as_ref() == RECOVERY_RECENT_ID {
            self.request_recover_pending(window, cx);
        } else {
            self.open_recent_path(PathBuf::from(id.as_ref()), window, cx);
        }
    }

    fn request_recover_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chrome.new_doc_modal_open = false;
        self.request_document_action(PendingDocumentAction::RecoverPending, window, cx);
    }

    pub(crate) fn save_file(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.save_file_then(save_as, None, window, cx);
    }

    pub(crate) fn request_document_action(
        &mut self,
        action: PendingDocumentAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.doc_io.file_op.is_some() {
            return;
        }
        self.flush_before_save(window, cx);
        if !self.session.is_dirty() {
            self.perform_document_action(action, window, cx);
            return;
        }

        self.doc_io.file_op = Some(FileOpKind::Confirming);
        let prompt = format!("Save changes to {}?", self.document_title());
        let rx = self.show_dialog(
            DialogSpec::new(prompt)
                .level(DialogLevel::Warning)
                .message("Your changes will be lost if you don't save them.")
                .button(DialogButton::primary("Save"))
                .button(DialogButton::destructive("Don't Save"))
                .button(DialogButton::cancel("Cancel"))
                .default_button(0)
                .cancel_button(2),
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = rx.await.unwrap_or(2);
            let _ = this.update_in(cx, |this, window, cx| {
                this.doc_io.file_op = None;
                match answer {
                    0 => this.save_file_then(false, Some(action), window, cx),
                    1 => this.perform_document_action(action, window, cx),
                    _ => cx.notify(),
                }
            });
        })
        .detach();
    }

    fn perform_document_action(
        &mut self,
        action: PendingDocumentAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PendingDocumentAction::NewDocument => self.reset_to_new_document(cx),
            PendingDocumentAction::OpenFileDialog => self.prompt_open_unchecked(window, cx),
            PendingDocumentAction::OpenPath(path) => {
                self.start_background_load(path, None, window, cx);
            }
            PendingDocumentAction::RecoverPending => self.recover_pending_unchecked(window, cx),
            PendingDocumentAction::CloseWindow => {
                self.close_all_pip_overlays(cx);
                recovery::clear_recovery();
                self.doc_io.force_closing = true;
                window.remove_window();
            }
            PendingDocumentAction::RestartForUpdate(exe) => {
                if self.relaunch_after_update(exe, cx) {
                    self.close_all_pip_overlays(cx);
                    recovery::clear_recovery();
                    self.doc_io.force_closing = true;
                    window.remove_window();
                }
            }
        }
    }

    fn reset_to_new_document(&mut self, cx: &mut Context<Self>) {
        self.close_all_pip_overlays(cx);
        self.clear_document_transient_state();
        self.session.replace_document(Document::new());
        let screen = self.session.context().viewport().screen_size();
        *self.session.context_mut().viewport_mut() = Viewport::new(screen);
        self.session.set_tool(ToolKind::Select);
        self.doc_io.reset_for_new_document();
        recovery::clear_recovery();
        self.sync_recovery_entry();
        cx.notify();
    }

    fn recover_pending_unchecked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(manifest) = recovery::check_pending_recovery() else {
            self.sync_recovery_entry();
            cx.notify();
            return;
        };
        let pkg_path = recovery::recovery_package_path();
        self.start_background_load(pkg_path, Some(manifest), window, cx);
    }

    fn sync_recovery_entry(&mut self) {
        self.chrome.recovery_entry = recovery::check_pending_recovery()
            .as_ref()
            .map(recovery_recent_entry);
    }

    fn prompt_open_unchecked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc_io.file_op.is_some() {
            return;
        }
        self.doc_io.file_op = Some(FileOpKind::Picking);
        cx.spawn_in(window, async move |this, cx| {
            let picked = match cx.update(|_window, cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Open .duckx".into()),
                })
            }) {
                Ok(rx) => picker_outcome(rx.await),
                Err(_) => PickerOutcome::Cancelled,
            };

            let _ = this.update_in(cx, |this, window, cx| {
                this.doc_io.file_op = None;
                if let PickerOutcome::Failed(message) = &picked {
                    this.report_picker_error(message.clone(), cx);
                }
                if let PickerOutcome::Picked(path) =
                    picked.map_picked(|paths| paths.into_iter().next())
                {
                    this.start_background_load(path, None, window, cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_file_then(
        &mut self,
        save_as: bool,
        after_save: Option<PendingDocumentAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.doc_io.file_op.is_some() {
            return;
        }
        self.flush_before_save(window, cx);
        if !save_as && let Some(path) = self.doc_io.path.clone() {
            self.start_background_save(path, after_save, window, cx);
            return;
        }

        let directory = save_directory(
            self.doc_io
                .path
                .as_deref()
                .or(self.doc_io.legacy_source_path.as_deref()),
        );
        let suggested = self
            .doc_io
            .path
            .as_deref()
            .or(self.doc_io.legacy_source_path.as_deref())
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled.duckx".to_string());

        self.doc_io.file_op = Some(FileOpKind::Picking);
        cx.spawn_in(window, async move |this, cx| {
            let picked = match cx
                .update(|_window, cx| cx.prompt_for_new_path(&directory, Some(&suggested)))
            {
                Ok(rx) => picker_outcome(rx.await),
                Err(_) => PickerOutcome::Cancelled,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.doc_io.file_op = None;
                if let PickerOutcome::Failed(message) = &picked {
                    this.report_picker_error(message.clone(), cx);
                }
                if let PickerOutcome::Picked(path) = picked {
                    let path = with_duckx_extension(path);
                    this.start_background_save(path, after_save, window, cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn capture_save_snapshot(&self) -> (u64, DuckxSaveSnapshot) {
        let epoch = self.session.epoch();
        let viewport = self.session.context().viewport();
        let pan = viewport.pan();
        let view = SavedView {
            pan: [pan.x, pan.y],
            zoom: viewport.zoom(),
        };
        let selection = self.session.selection().iter().collect();
        let snapshot = DuckxSaveSnapshot::capture(
            self.session.document(),
            SaveOptions {
                view: Some(view),
                selection,
                app_name: Some("duckx-canvas".to_string()),
                app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            },
        );
        (epoch, snapshot)
    }

    fn start_background_save(
        &mut self,
        path: PathBuf,
        after_save: Option<PendingDocumentAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (save_epoch, snapshot) = self.capture_save_snapshot();
        self.doc_io.file_op_seq = self.doc_io.file_op_seq.wrapping_add(1);
        let seq = self.doc_io.file_op_seq;
        self.doc_io.file_op = Some(FileOpKind::Saving {
            label: "Saving…".into(),
            show_overlay: false,
            anim: 0.0,
        });
        self.arm_file_op_overlay_delay(seq, window, cx);

        let (task_id, _) = self.tasks.start_with_icon(
            crate::tasks::TaskStart {
                kind: TaskKind::DocumentIo,
                icon: "device-floppy",
                title: format!("Saving {}", file_display_name(&path)),
                detail: None,
                progress: None,
                cancellable: false,
            },
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        self.request_task_pump(cx);

        let path_bg = path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    snapshot
                        .write_atomic(&path_bg)
                        .map_err(|err| err.to_string())
                })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.doc_io.file_op = None;
                let queued = this.doc_io.pending_after_save.take();
                match result {
                    Ok(()) => {
                        this.tasks.complete(task_id, None);
                        this.session.mark_saved_at(save_epoch);
                        this.doc_io.path = Some(path.clone());
                        this.doc_io.legacy_source_path = None;
                        this.note_recent_document(&path);
                        this.doc_io.status = None;
                        this.doc_io.last_autosaved_epoch = save_epoch;
                        recovery::clear_recovery();
                        this.sync_recovery_entry();
                        this.show_toast(
                            SnackbarKind::Success,
                            format!("Saved {}", file_display_name(&path)),
                            cx,
                        );
                        if let Some(action) = after_save.or(queued) {
                            this.perform_document_action(action, window, cx);
                            return;
                        }
                    }
                    Err(err) => {
                        this.tasks.fail(task_id, err.clone());
                        log::error!("Save failed ({}): {err}", path.display());
                        this.doc_io.status = Some(format!("Save failed: {err}"));
                        this.show_toast(SnackbarKind::Error, format!("Save failed: {err}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_background_load(
        &mut self,
        path: PathBuf,
        recovery_manifest: Option<RecoveryManifest>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.doc_io.file_op.is_some() {
            return;
        }
        self.doc_io.file_op_seq = self.doc_io.file_op_seq.wrapping_add(1);
        let seq = self.doc_io.file_op_seq;
        self.doc_io.file_op = Some(FileOpKind::Opening {
            label: "Opening…".into(),
            show_overlay: false,
            anim: 0.0,
        });
        self.arm_file_op_overlay_delay(seq, window, cx);

        let (task_id, _) = self.tasks.start_with_icon(
            crate::tasks::TaskStart {
                kind: TaskKind::DocumentIo,
                icon: "folder-open",
                title: format!("Opening {}", file_display_name(&path)),
                detail: None,
                progress: None,
                cancellable: false,
            },
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        self.request_task_pump(cx);

        let path_bg = path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load_duckx_path(&path_bg).map_err(|err| err.to_string()) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.doc_io.file_op = None;
                match result {
                    Ok(package) => {
                        this.tasks.complete(task_id, None);
                        this.install_loaded_package(package, path, recovery_manifest, window, cx);
                    }
                    Err(err) => {
                        this.tasks.fail(task_id, err.clone());
                        this.chrome.refresh_recent_existence();
                        log::error!("Open failed ({}): {err}", path.display());
                        this.doc_io.status = Some(format!("Open failed: {err}"));
                        this.show_toast(SnackbarKind::Error, format!("Open failed: {err}"), cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn install_loaded_package(
        &mut self,
        package: LoadedPackage,
        path: PathBuf,
        recovery_manifest: Option<RecoveryManifest>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_pip_overlays(cx);
        self.clear_document_transient_state();
        self.session.replace_document(package.document);

        let existing_screen = self.session.context().viewport().screen_size();
        let screen = if existing_screen.x > 2.0 && existing_screen.y > 2.0 {
            existing_screen
        } else {
            let vp = window.viewport_size();
            Vec2::new(vp.width.as_f32().max(1.0), vp.height.as_f32().max(1.0))
        };
        let mut next_viewport = Viewport::new(screen);
        match package.view {
            Some(LoadedView::WorldCenter(view)) => {
                next_viewport.set_zoom(view.zoom);
                next_viewport.set_pan(Vec2::new(view.pan[0], view.pan[1]));
            }
            Some(LoadedView::LegacyScreenPan { pan, zoom }) => {
                next_viewport.set_from_legacy(Vec2::new(pan[0], pan[1]), zoom);
            }
            None => {}
        }
        *self.session.context_mut().viewport_mut() = next_viewport;
        self.session.select_set(package.selection);
        self.copy_files.needs_initial_scan = true;
        self.doc_io.status = None;
        let package_recovery = package.recovery;

        if let Some(manifest) = recovery_manifest {
            self.session.mark_dirty();
            self.doc_io.path = manifest.original_path;
            self.doc_io.legacy_source_path = None;
            self.doc_io.last_autosaved_epoch = 0;
            self.show_toast(
                SnackbarKind::Info,
                format!("Recovered unsaved changes for {}", manifest.display_name),
                cx,
            );
            if package_recovery.has_abnormalities() {
                self.open_package_recovery_modal(package_recovery);
            }
            cx.notify();
            return;
        }

        self.doc_io.last_autosaved_epoch = 0;
        recovery::clear_recovery();
        self.sync_recovery_entry();
        self.note_recent_document(&path);

        match package.origin {
            PackageOrigin::V3 | PackageOrigin::V2 => {
                self.doc_io.path = Some(path);
                self.doc_io.legacy_source_path = None;
            }
            PackageOrigin::LegacyV4(report) => {
                // Keep `self.doc_io.path` unset so `Ctrl+S` opens Save As instead of overwriting
                // a legacy v4 file that may hold unported frames, nodes, or links.
                self.doc_io.path = None;
                self.doc_io.legacy_source_path = Some(path);
                if let Some(summary) = report.summary() {
                    self.show_toast(
                        SnackbarKind::Warning,
                        format!("Imported legacy file ({summary})"),
                        cx,
                    );
                } else {
                    self.show_toast(SnackbarKind::Info, "Imported legacy v4 file", cx);
                }
            }
        }
        if package_recovery.has_abnormalities() {
            self.open_package_recovery_modal(package_recovery);
        }
        cx.notify();
    }

    pub(crate) fn run_startup_file_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc_io.startup_checked {
            return;
        }
        self.doc_io.startup_checked = true;
        if let Some(path) = self.doc_io.initial_path.take() {
            self.start_background_load(path, None, window, cx);
            return;
        }
        let Some(manifest) = recovery::check_pending_recovery() else {
            return;
        };
        self.doc_io.file_op = Some(FileOpKind::Confirming);
        let title = format!("Recover unsaved changes for \"{}\"?", manifest.display_name);
        let rx = self.show_dialog(
            DialogSpec::new(title)
                .level(DialogLevel::Info)
                .message("Duckx Canvas found an autosaved recovery copy from a previous session.")
                .button(DialogButton::primary("Recover"))
                .button(DialogButton::destructive("Discard"))
                .default_button(0)
                .cancel_button(1),
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = rx.await.unwrap_or(1);
            let _ = this.update_in(cx, |this, window, cx| {
                this.doc_io.file_op = None;
                if answer == 0 {
                    let pkg_path = recovery::recovery_package_path();
                    this.start_background_load(pkg_path, Some(manifest), window, cx);
                } else {
                    recovery::clear_recovery();
                    this.sync_recovery_entry();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn ensure_autosave_timer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc_io.autosave_started {
            return;
        }
        self.doc_io.autosave_started = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(AUTOSAVE_INTERVAL_SECS))
                    .await;
                let job = this
                    .update_in(cx, |this, _window, cx| {
                        this.sync_all_pip_states_to_document(cx);
                        this.prepare_autosave_job()
                    })
                    .ok()
                    .flatten();
                let Some((epoch, snapshot, manifest)) = job else {
                    continue;
                };
                let result = cx
                    .background_executor()
                    .spawn(async move { recovery::write_recovery_snapshot(&snapshot, &manifest) })
                    .await;
                let keep_going = this
                    .update_in(cx, |this, _window, _cx| {
                        this.doc_io.autosave_in_flight = false;
                        match result {
                            Ok(()) => {
                                this.doc_io.last_autosaved_epoch = epoch;
                                this.sync_recovery_entry();
                                if this.chrome.new_doc_modal_open {
                                    _cx.notify();
                                }
                            }
                            Err(err) => log::warn!("Autosave recovery failed: {err}"),
                        }
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn prepare_autosave_job(&mut self) -> Option<(u64, DuckxSaveSnapshot, RecoveryManifest)> {
        if !self.session.is_dirty()
            || self.doc_io.autosave_in_flight
            || self.doc_io.file_op.is_some()
            || self.inline_edit.target.is_some()
            || self.has_active_gesture()
        {
            return None;
        }
        let epoch = self.session.epoch();
        if epoch == self.doc_io.last_autosaved_epoch {
            return None;
        }
        self.doc_io.autosave_in_flight = true;
        let (_, snapshot) = self.capture_save_snapshot();
        let manifest = RecoveryManifest {
            original_path: self.doc_io.path.clone(),
            display_name: self.document_title(),
            saved_at_unix: recovery::current_unix_secs(),
        };
        Some((epoch, snapshot, manifest))
    }

    fn arm_file_op_overlay_delay(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(OVERLAY_DELAY_MS))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.doc_io.file_op_seq != seq {
                    return;
                }
                match &mut this.doc_io.file_op {
                    Some(FileOpKind::Saving { show_overlay, .. })
                    | Some(FileOpKind::Opening { show_overlay, .. }) => {
                        *show_overlay = true;
                        cx.notify();
                        this.poll_file_op_anim(seq, window, cx);
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }

    fn poll_file_op_anim(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc_io.file_op_seq != seq {
            return;
        }
        let active = matches!(
            self.doc_io.file_op,
            Some(
                FileOpKind::Saving {
                    show_overlay: true,
                    ..
                } | FileOpKind::Opening {
                    show_overlay: true,
                    ..
                }
            )
        );
        if !active {
            return;
        }
        let view = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                if this.doc_io.file_op_seq != seq {
                    return;
                }
                match &mut this.doc_io.file_op {
                    Some(FileOpKind::Saving { anim, .. })
                    | Some(FileOpKind::Opening { anim, .. }) => {
                        *anim = (*anim + 0.025) % 1.0;
                        cx.notify();
                        this.poll_file_op_anim(seq, window, cx);
                    }
                    _ => {}
                }
            });
        });
    }

    pub(crate) fn file_op_overlay(&self, theme: &Theme, density: Density) -> Option<AnyElement> {
        let (label, anim) = self.doc_io.file_op.as_ref()?.visible_progress()?;
        Some(
            ModalBackdrop::new("file-op-backdrop")
                .theme(theme.clone())
                .child(
                    Frame::large()
                        .surface(SurfaceKind::Floating)
                        .elevation(Elevation::Floating)
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Frame::medium()
                                .transparent()
                                .col()
                                .align_center()
                                .theme(theme.clone())
                                .density(density)
                                .child(
                                    UiText::new(label.clone())
                                        .md()
                                        .medium()
                                        .primary()
                                        .theme(theme.clone()),
                                )
                                .child(
                                    ProgressBar::indeterminate(anim)
                                        .width(px(240.0))
                                        .theme(theme.clone())
                                        .density(density),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

pub(crate) fn recovery_recent_entry(manifest: &RecoveryManifest) -> RecentDocumentEntry {
    let name = {
        let trimmed = manifest.display_name.trim();
        if trimmed.is_empty() {
            "Untitled".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let detail = manifest
        .original_path
        .as_deref()
        .map(crate::recent_docs::display_path)
        .filter(|path| !path.trim().is_empty())
        .unwrap_or_else(|| "Unsaved recovery from a previous session".to_string());
    RecentDocumentEntry::new(RECOVERY_RECENT_ID, name, detail).badge("Recovery")
}

pub(crate) fn file_display_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

pub(crate) fn save_directory(path: Option<&Path>) -> PathBuf {
    path.and_then(|path| path.parent())
        .filter(|path| path.is_dir())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn with_duckx_extension(path: PathBuf) -> PathBuf {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("duckx"))
    {
        path
    } else {
        let mut name = path.into_os_string();
        name.push(".duckx");
        PathBuf::from(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_duckx_extension_handles_missing_and_dotted_filenames() {
        assert_eq!(
            with_duckx_extension(PathBuf::from("C:/boards/my.board")),
            PathBuf::from("C:/boards/my.board.duckx")
        );
        assert_eq!(
            with_duckx_extension(PathBuf::from("C:/boards/demo.DUCKX")),
            PathBuf::from("C:/boards/demo.DUCKX")
        );
        assert_eq!(
            with_duckx_extension(PathBuf::from("untitled")),
            PathBuf::from("untitled.duckx")
        );
    }

    #[test]
    fn recovery_recent_entry_lists_untitled_and_saved_paths() {
        let untitled = recovery_recent_entry(&RecoveryManifest {
            original_path: None,
            display_name: "  ".into(),
            saved_at_unix: 0,
        });
        assert_eq!(untitled.id.as_ref(), RECOVERY_RECENT_ID);
        assert_eq!(untitled.name.as_ref(), "Untitled");
        assert_eq!(
            untitled.detail.as_ref(),
            "Unsaved recovery from a previous session"
        );
        assert_eq!(untitled.badge.as_deref(), Some("Recovery"));
        assert!(!untitled.missing);

        let named = recovery_recent_entry(&RecoveryManifest {
            original_path: Some(PathBuf::from(r"E:\Work\Duckx Canvas\The Canvas.duckx")),
            display_name: "The Canvas.duckx".into(),
            saved_at_unix: 1,
        });
        assert_eq!(named.name.as_ref(), "The Canvas.duckx");
        assert_eq!(
            named.detail.as_ref(),
            r"E:\Work\Duckx Canvas\The Canvas.duckx"
        );
        assert_eq!(named.badge.as_deref(), Some("Recovery"));
    }

    #[test]
    fn save_directory_falls_back_when_parent_missing() {
        let fallback = save_directory(None);
        assert!(fallback.exists() || fallback == Path::new("."));
        let dir = std::env::temp_dir();
        let file = dir.join("sample.duckx");
        assert_eq!(save_directory(Some(&file)), dir);
    }
}
