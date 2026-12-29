//! Frame sync: Append frames from another package, pull a selected frame from
//! its linked source, and push it back out.
//!
//! Each run is one background job guarded by [`FrameSyncState::busy`]. `epoch`
//! invalidates answers that arrive after the document was replaced underneath.

use duckx_core::{
    Document, FrameImport, FrameSnapshot, FrameSource, FrameSyncMode, ImportFrames, LoadedPackage,
    LoadedView, MergeFrameFrom, ObjectId, SaveOptions, SavedView, SetFrameSource,
    append_frame_snapshot, is_frame, load_duckx_path, merge_frame_into_document,
    save_duckx_to_path,
};
use gpui::prelude::FluentBuilder;
use gpui_duckx::{Checkbox, Column, ModalBackdrop, Row};

use super::*;
use crate::file_ops::file_display_name;

/// Loaded `.duckx` frames awaiting user selection before importing into the canvas.
pub(crate) struct PendingFrameAppend {
    pub(crate) source_path: PathBuf,
    pub(crate) snapshots: Vec<FrameSnapshot>,
    pub(crate) selected: Vec<bool>,
    pub(crate) scroll_handle: ScrollHandle,
}

impl PendingFrameAppend {
    pub(crate) fn new(source_path: PathBuf, snapshots: Vec<FrameSnapshot>) -> Self {
        let selected = vec![true; snapshots.len()];
        Self {
            source_path,
            snapshots,
            selected,
            scroll_handle: ScrollHandle::new(),
        }
    }

    pub(crate) fn selected_count(&self) -> usize {
        self.selected.iter().filter(|checked| **checked).count()
    }

    pub(crate) fn all_selected(&self) -> bool {
        !self.selected.is_empty() && self.selected.iter().all(|checked| *checked)
    }

    pub(crate) fn some_selected(&self) -> bool {
        self.selected.iter().any(|checked| *checked)
    }

    pub(crate) fn toggle(&mut self, index: usize) {
        if let Some(checked) = self.selected.get_mut(index) {
            *checked = !*checked;
        }
    }

    pub(crate) fn toggle_all(&mut self) {
        let target = !self.all_selected();
        self.selected.fill(target);
    }

    pub(crate) fn take_selected(self) -> (PathBuf, Vec<FrameSnapshot>) {
        let chosen = self
            .snapshots
            .into_iter()
            .zip(self.selected)
            .filter_map(|(snapshot, checked)| checked.then_some(snapshot))
            .collect();
        (self.source_path, chosen)
    }
}

/// Frame sync run state. Frame sync has no popovers of its own: `reset` drops
/// any in-flight run and pending append modal when the document goes away.
#[derive(Default)]
pub(crate) struct FrameSyncState {
    epoch: u64,
    busy: bool,
    pending_append: Option<PendingFrameAppend>,
}

impl FrameSyncState {
    pub(crate) fn close_popovers(&mut self) {}

    pub(crate) fn has_pending_append(&self) -> bool {
        self.pending_append.is_some()
    }

    pub(crate) fn cancel_pending_append(&mut self) -> bool {
        self.pending_append.take().is_some()
    }

    pub(crate) fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.busy = false;
        self.pending_append = None;
    }
}

/// First frame in `document`, preferring the one recorded under `key`.
fn find_frame(document: &Document, key: Option<&str>) -> Option<ObjectId> {
    if let Some(key) = key
        && let Some((id, _)) = document
            .iter_objects()
            .find(|(_, object)| object.key() == key)
    {
        return Some(id);
    }
    document
        .iter_objects()
        .map(|(id, _)| id)
        .find(|id| matches!(document.object_payload(*id), Some(Payload::Frame(_))))
}

/// The camera and selection to keep when rewriting a package.
fn save_options_for(package: &LoadedPackage) -> SaveOptions {
    let view = match &package.view {
        Some(LoadedView::WorldCenter(view)) => Some(*view),
        Some(LoadedView::LegacyScreenPan { pan, zoom }) => Some(SavedView {
            pan: *pan,
            zoom: *zoom,
        }),
        None => None,
    };
    let selection = package
        .selection
        .iter()
        .copied()
        .filter(|id| package.document.object(*id).is_some())
        .collect();
    SaveOptions {
        view,
        selection,
        app_name: Some("duckx-canvas".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
    }
}

fn frame_link(document: &Document, frame_id: ObjectId) -> Option<FrameSource> {
    match document.object_payload(frame_id)? {
        Payload::Frame(frame) => frame.source.clone(),
        _ => None,
    }
}

impl Editor {
    /// Appends selected frames from a chosen `.duckx` file as one undo step.
    pub(crate) fn append_frames_from_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.frame_sync.busy || self.frame_sync.has_pending_append() {
            return;
        }
        self.frame_sync.busy = true;
        let epoch = self.frame_sync.epoch;
        cx.spawn_in(window, async move |this, cx| {
            let picked = match cx.update(|_window, cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Append containers from .duckx".into()),
                })
            }) {
                Ok(rx) => picker_outcome(rx.await),
                Err(_) => PickerOutcome::Cancelled,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.frame_sync.epoch != epoch {
                    return;
                }
                match picked {
                    PickerOutcome::Picked(paths) => match paths.into_iter().next() {
                        Some(path) => this.load_frames_to_append(path, window, cx),
                        None => {
                            this.frame_sync.busy = false;
                            cx.notify();
                        }
                    },
                    PickerOutcome::Failed(message) => {
                        this.frame_sync.busy = false;
                        this.report_picker_error(message, cx);
                    }
                    PickerOutcome::Cancelled => {
                        this.frame_sync.busy = false;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn load_frames_to_append(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.frame_sync.epoch;
        let path_bg = path.clone();
        let (task_id, _) = self.tasks.start_with_icon(
            crate::tasks::TaskStart {
                kind: TaskKind::DocumentIo,
                icon: "package-import",
                title: format!("Reading {}", file_display_name(&path)),
                detail: None,
                progress: None,
                cancellable: false,
            },
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        self.request_task_pump(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load_duckx_path(&path_bg).map_err(|err| err.to_string()) })
                .await;
            let _ = this.update_in(cx, |this, _window, cx| {
                this.frame_sync.busy = false;
                if this.frame_sync.epoch != epoch {
                    this.tasks.fail(task_id, "Cancelled");
                    return;
                }
                match result {
                    Ok(package) => {
                        this.tasks.complete(task_id, None);
                        this.open_frame_append_picker(package, path, cx);
                    }
                    Err(err) => {
                        this.tasks.fail(task_id, err.clone());
                        this.show_toast(SnackbarKind::Error, format!("Append failed: {err}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_frame_append_picker(
        &mut self,
        package: LoadedPackage,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let frames: Vec<ObjectId> = package
            .document
            .iter_objects()
            .map(|(id, _)| id)
            .filter(|id| {
                matches!(
                    package.document.object_payload(*id),
                    Some(Payload::Frame(_))
                )
            })
            .collect();
        let snapshots: Vec<FrameSnapshot> = frames
            .iter()
            .filter_map(|id| FrameSnapshot::capture(&package.document, *id))
            .collect();
        if snapshots.is_empty() {
            self.show_toast(SnackbarKind::Warning, "No containers found", cx);
            return;
        }
        self.frame_sync.pending_append = Some(PendingFrameAppend::new(path, snapshots));
    }

    pub(crate) fn toggle_pending_frame_append(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(pending) = self.frame_sync.pending_append.as_mut() {
            pending.toggle(index);
            cx.notify();
        }
    }

    pub(crate) fn toggle_all_pending_frame_append(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.frame_sync.pending_append.as_mut() {
            pending.toggle_all();
            cx.notify();
        }
    }

    pub(crate) fn cancel_pending_frame_append(&mut self, cx: &mut Context<Self>) {
        if self.frame_sync.cancel_pending_append() {
            cx.notify();
        }
    }

    pub(crate) fn confirm_pending_frame_append(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.frame_sync.pending_append.as_ref() else {
            return;
        };
        if pending.selected_count() == 0 {
            return;
        }
        let Some(pending) = self.frame_sync.pending_append.take() else {
            return;
        };
        let (source_path, chosen) = pending.take_selected();
        self.append_frame_snapshots(chosen, source_path, cx);
    }

    fn append_frame_snapshots(
        &mut self,
        snapshots: Vec<FrameSnapshot>,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if snapshots.is_empty() {
            return;
        }

        // Land the group centred on the current viewport, keeping the frames'
        // layout from the source package.
        let mut min = Vec2::new(f32::INFINITY, f32::INFINITY);
        let mut max = Vec2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
        for snapshot in &snapshots {
            let origin = snapshot.frame_transform.translation;
            min.x = min.x.min(origin.x);
            min.y = min.y.min(origin.y);
            max.x = max.x.max(origin.x + snapshot.frame.width);
            max.y = max.y.max(origin.y + snapshot.frame.height);
        }
        let viewport = self.session.context().viewport();
        let screen = viewport.screen_size();
        let center = viewport.screen_to_world(Vec2::new(screen.x * 0.5, screen.y * 0.5));
        let offset = Vec2::new(
            center.x - (min.x + max.x) * 0.5,
            center.y - (min.y + max.y) * 0.5,
        );
        let items = snapshots
            .into_iter()
            .map(|snapshot| {
                let origin = snapshot.frame_transform.translation;
                FrameImport {
                    position: Vec2::new(origin.x + offset.x, origin.y + offset.y),
                    snapshot,
                }
            })
            .collect();

        let source_path = path.display().to_string();
        let OpResult::Done(imported) = self.session.exec(ImportFrames { items, source_path })
        else {
            self.show_toast(SnackbarKind::Error, "Append failed", cx);
            return;
        };
        let count = imported.len();
        self.session.set_mode(EditorMode::Object);
        self.session.set_tool(ToolKind::Select);
        self.show_toast(
            SnackbarKind::Info,
            format!(
                "Appended {count} container{}",
                if count == 1 { "" } else { "s" }
            ),
            cx,
        );
        cx.notify();
    }

    /// Replaces the selected frame with the one it links to (or a picked file).
    pub(crate) fn update_frame_from_source(
        &mut self,
        frame_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.frame_sync.busy
            || self.frame_sync.has_pending_append()
            || !is_frame(self.session.document(), frame_id)
        {
            return;
        }
        self.frame_sync.busy = true;
        let epoch = self.frame_sync.epoch;
        let rx = self.show_dialog(
            DialogSpec::new("Update From")
                .message("Update this container from its source .duckx file?")
                .level(DialogLevel::Info)
                .button(DialogButton::primary("Update All"))
                .button(DialogButton::secondary("New Objects"))
                .button(DialogButton::cancel("Cancel"))
                .default_button(0)
                .cancel_button(2),
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = rx.await.unwrap_or(2);
            let _ = this.update_in(cx, |this, window, cx| {
                if this.frame_sync.epoch != epoch {
                    return;
                }
                let mode = match answer {
                    0 => FrameSyncMode::UpdateAll,
                    1 => FrameSyncMode::NewObjects,
                    _ => {
                        this.frame_sync.busy = false;
                        cx.notify();
                        return;
                    }
                };
                match frame_link(this.session.document(), frame_id) {
                    Some(link) => {
                        let path = PathBuf::from(link.path);
                        this.merge_frame_from_path(
                            path,
                            frame_id,
                            Some(link.frame_key),
                            mode,
                            window,
                            cx,
                        );
                    }
                    None => this.pick_frame_source(frame_id, mode, window, cx),
                }
            });
        })
        .detach();
    }

    fn pick_frame_source(
        &mut self,
        frame_id: ObjectId,
        mode: FrameSyncMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.frame_sync.epoch;
        cx.spawn_in(window, async move |this, cx| {
            let picked = match cx.update(|_window, cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Container source .duckx".into()),
                })
            }) {
                Ok(rx) => picker_outcome(rx.await),
                Err(_) => PickerOutcome::Cancelled,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.frame_sync.epoch != epoch {
                    return;
                }
                match picked {
                    PickerOutcome::Picked(paths) => match paths.into_iter().next() {
                        Some(path) => {
                            this.merge_frame_from_path(path, frame_id, None, mode, window, cx)
                        }
                        None => {
                            this.frame_sync.busy = false;
                            cx.notify();
                        }
                    },
                    PickerOutcome::Failed(message) => {
                        this.frame_sync.busy = false;
                        this.report_picker_error(message, cx);
                    }
                    PickerOutcome::Cancelled => {
                        this.frame_sync.busy = false;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn merge_frame_from_path(
        &mut self,
        path: PathBuf,
        frame_id: ObjectId,
        frame_key: Option<String>,
        mode: FrameSyncMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.frame_sync.epoch;
        let path_bg = path.clone();
        let (task_id, _) = self.tasks.start_with_icon(
            crate::tasks::TaskStart {
                kind: TaskKind::DocumentIo,
                icon: "refresh",
                title: format!("Reading {}", file_display_name(&path)),
                detail: None,
                progress: None,
                cancellable: false,
            },
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        self.request_task_pump(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load_duckx_path(&path_bg).map_err(|err| err.to_string()) })
                .await;
            let _ = this.update_in(cx, |this, _window, cx| {
                this.frame_sync.busy = false;
                if this.frame_sync.epoch != epoch {
                    this.tasks.fail(task_id, "Cancelled");
                    return;
                }
                let package = match result {
                    Ok(package) => {
                        this.tasks.complete(task_id, None);
                        package
                    }
                    Err(err) => {
                        this.tasks.fail(task_id, err.clone());
                        this.show_toast(
                            SnackbarKind::Error,
                            format!("Update from failed: {err}"),
                            cx,
                        );
                        return;
                    }
                };
                let Some(source_id) = find_frame(&package.document, frame_key.as_deref()) else {
                    this.show_toast(SnackbarKind::Warning, "No containers found", cx);
                    return;
                };
                let Some(snapshot) = FrameSnapshot::capture(&package.document, source_id) else {
                    this.show_toast(SnackbarKind::Warning, "No containers found", cx);
                    return;
                };
                let source = Some(FrameSource {
                    path: path.display().to_string(),
                    frame_key: snapshot.frame_key.clone(),
                });
                let OpResult::Done(count) = this.session.exec(MergeFrameFrom {
                    frame_id,
                    snapshot,
                    mode,
                    source,
                }) else {
                    this.show_toast(SnackbarKind::Error, "Update from failed", cx);
                    return;
                };
                this.show_toast(
                    SnackbarKind::Info,
                    format!(
                        "Container updated ({count} change{})",
                        if count == 1 { "" } else { "s" }
                    ),
                    cx,
                );
                cx.notify();
            });
        })
        .detach();
    }

    /// Writes the selected frame into its linked (or a picked) `.duckx` file.
    pub(crate) fn update_frame_to_source(
        &mut self,
        frame_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.frame_sync.busy
            || self.frame_sync.has_pending_append()
            || !is_frame(self.session.document(), frame_id)
        {
            return;
        }
        self.frame_sync.busy = true;
        let epoch = self.frame_sync.epoch;
        let rx = self.show_dialog(
            DialogSpec::new("Update To")
                .message("Update the linked .duckx file from this container?")
                .level(DialogLevel::Info)
                .button(DialogButton::primary("Update All"))
                .button(DialogButton::secondary("New Objects"))
                .button(DialogButton::cancel("Cancel"))
                .default_button(0)
                .cancel_button(2),
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = rx.await.unwrap_or(2);
            let _ = this.update_in(cx, |this, window, cx| {
                if this.frame_sync.epoch != epoch {
                    return;
                }
                let mode = match answer {
                    0 => FrameSyncMode::UpdateAll,
                    1 => FrameSyncMode::NewObjects,
                    _ => {
                        this.frame_sync.busy = false;
                        cx.notify();
                        return;
                    }
                };
                match frame_link(this.session.document(), frame_id) {
                    Some(link) => {
                        let path = PathBuf::from(link.path);
                        this.write_frame_to_path(
                            path,
                            frame_id,
                            Some(link.frame_key),
                            mode,
                            window,
                            cx,
                        );
                    }
                    None => this.pick_frame_target(frame_id, mode, window, cx),
                }
            });
        })
        .detach();
    }

    fn pick_frame_target(
        &mut self,
        frame_id: ObjectId,
        mode: FrameSyncMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.frame_sync.epoch;
        cx.spawn_in(window, async move |this, cx| {
            let picked = match cx.update(|_window, cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Write container to .duckx".into()),
                })
            }) {
                Ok(rx) => picker_outcome(rx.await),
                Err(_) => PickerOutcome::Cancelled,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.frame_sync.epoch != epoch {
                    return;
                }
                match picked {
                    PickerOutcome::Picked(paths) => match paths.into_iter().next() {
                        Some(path) => {
                            this.write_frame_to_path(path, frame_id, None, mode, window, cx)
                        }
                        None => {
                            this.frame_sync.busy = false;
                            cx.notify();
                        }
                    },
                    PickerOutcome::Failed(message) => {
                        this.frame_sync.busy = false;
                        this.report_picker_error(message, cx);
                    }
                    PickerOutcome::Cancelled => {
                        this.frame_sync.busy = false;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn write_frame_to_path(
        &mut self,
        path: PathBuf,
        frame_id: ObjectId,
        target_key: Option<String>,
        mode: FrameSyncMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.doc_io.path.as_deref() == Some(path.as_path()) {
            self.frame_sync.busy = false;
            self.show_toast(SnackbarKind::Error, "Pick a different file to update", cx);
            return;
        }
        let Some(snapshot) = FrameSnapshot::capture(self.session.document(), frame_id) else {
            self.frame_sync.busy = false;
            self.show_toast(SnackbarKind::Error, "Update to failed", cx);
            return;
        };
        let local_key = snapshot.frame_key.clone();
        let epoch = self.frame_sync.epoch;
        let path_bg = path.clone();
        let (task_id, _) = self.tasks.start_with_icon(
            crate::tasks::TaskStart {
                kind: TaskKind::DocumentIo,
                icon: "package-export",
                title: format!("Writing {}", file_display_name(&path)),
                detail: None,
                progress: None,
                cancellable: false,
            },
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        self.request_task_pump(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut package = load_duckx_path(&path_bg).map_err(|err| err.to_string())?;
                    match find_frame(&package.document, target_key.as_deref()) {
                        Some(target_id) => {
                            merge_frame_into_document(
                                &mut package.document,
                                target_id,
                                &snapshot,
                                mode,
                                None,
                            );
                        }
                        None => {
                            let position = snapshot.frame_transform.translation;
                            append_frame_snapshot(&mut package.document, &snapshot, position, None)
                                .map_err(|err| err.to_string())?;
                        }
                    }
                    let options = save_options_for(&package);
                    save_duckx_to_path(&path_bg, &package.document, options)
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, _window, cx| {
                this.frame_sync.busy = false;
                if this.frame_sync.epoch != epoch {
                    this.tasks.fail(task_id, "Cancelled");
                    return;
                }
                match result {
                    Ok(()) => {
                        this.tasks.complete(task_id, None);
                        let source = Some(FrameSource {
                            path: path.display().to_string(),
                            frame_key: local_key,
                        });
                        let _ = this.session.exec(SetFrameSource { frame_id, source });
                        this.show_toast(SnackbarKind::Info, "Container written", cx);
                    }
                    Err(err) => {
                        this.tasks.fail(task_id, err.clone());
                        this.show_toast(
                            SnackbarKind::Error,
                            format!("Update to failed: {err}"),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn frame_append_modal_overlay(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.frame_sync.pending_append.as_ref()?;
        let total = pending.snapshots.len();
        let selected_count = pending.selected_count();
        let all_selected = pending.all_selected();
        let some_selected = pending.some_selected();

        let sizes = density.sizes();
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let row_pad_y = px(theme.frame.gap(FrameTier::Medium));
        let hover_bg = to_hsla(theme.button_hover_bg());
        let border_color = to_hsla(theme.border);
        let view = cx.entity();

        let select_all_label = if total == 1 {
            "Select container".to_string()
        } else {
            format!("Select all ({selected_count}/{total})")
        };
        let select_all_row = Checkbox::new("frame-append-select-all", all_selected)
            .indeterminate(some_selected && !all_selected)
            .label(select_all_label)
            .theme(theme.clone())
            .density(density)
            .on_toggle({
                let view = view.clone();
                move |_, _, cx| {
                    view.update(cx, |this, cx| this.toggle_all_pending_frame_append(cx));
                }
            });

        let mut list_scroll = div()
            .id("frame-append-list-scroll")
            .w_full()
            .max_h(px(280.0))
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&pending.scroll_handle)
            .on_scroll(|_, window, cx| {
                cx.stop_propagation();
                window.refresh();
            })
            .flex()
            .flex_col();

        for (ix, snapshot) in pending.snapshots.iter().enumerate() {
            let checked = pending.selected.get(ix).copied().unwrap_or(false);
            let trimmed_name = snapshot.frame_name.trim();
            let title = if trimmed_name.is_empty() {
                format!("Container {}", ix + 1)
            } else {
                trimmed_name.to_string()
            };
            let count = snapshot.members.len();
            let meta = format!(
                "{count} {} · {}×{}",
                if count == 1 { "object" } else { "objects" },
                snapshot.frame.width.round() as i32,
                snapshot.frame.height.round() as i32,
            );

            let check = Checkbox::new(
                SharedString::from(format!("frame-append-check-{ix}")),
                checked,
            )
            .theme(theme.clone())
            .density(density)
            .on_toggle({
                let view = view.clone();
                move |_, _, cx| {
                    view.update(cx, |this, cx| this.toggle_pending_frame_append(ix, cx));
                }
            });

            let row = div()
                .id(SharedString::from(format!("frame-append-row-{ix}")))
                .w_full()
                .px(px(sizes.inset_x))
                .py(row_pad_y)
                .rounded(small_r)
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg))
                .when(ix > 0, |el| el.border_t_1().border_color(border_color))
                .on_mouse_down(MouseButton::Left, {
                    let view = view.clone();
                    move |_, _, cx| {
                        cx.stop_propagation();
                        view.update(cx, |this, cx| this.toggle_pending_frame_append(ix, cx));
                    }
                })
                .child(
                    Row::new()
                        .fill()
                        .gap_medium()
                        .theme(theme.clone())
                        .child(check)
                        .child(
                            Icon::new("package")
                                .size(px(sizes.icon_small))
                                .color(theme.text.secondary)
                                .theme(theme.clone()),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                UiText::new(title)
                                    .sm()
                                    .medium()
                                    .truncate()
                                    .theme(theme.clone()),
                            ),
                        )
                        .child(UiText::new(meta).xs().secondary().theme(theme.clone())),
                );
            list_scroll = list_scroll.child(row);
        }

        let list_frame = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .overflow_hidden()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .relative()
                    .w_full()
                    .overflow_hidden()
                    .child(list_scroll)
                    .child(
                        gpui_duckx::ScrollEdgeFade::vertical(&pending.scroll_handle)
                            .surface(gpui_duckx::SurfaceKind::Field)
                            .theme(theme.clone())
                            .density(density),
                    ),
            );

        let body = Column::new()
            .fill()
            .gap_medium()
            .theme(theme.clone())
            .density(density)
            .child(select_all_row)
            .child(list_frame);

        let cancel_btn = Button::new("Cancel")
            .id("frame-append-cancel")
            .theme(theme.clone())
            .density(density)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| this.cancel_pending_frame_append(cx));
                }
            });

        let confirm_label = match selected_count {
            0 => "Append".to_string(),
            1 => "Append 1 Container".to_string(),
            n => format!("Append {n} Containers"),
        };
        let confirm_btn = Button::new(confirm_label)
            .id("frame-append-confirm")
            .primary()
            .disabled(selected_count == 0)
            .theme(theme.clone())
            .density(density)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| this.confirm_pending_frame_append(cx));
                }
            });

        let modal = Modal::new("Append Containers")
            .id("frame-append-modal")
            .icon("package-import")
            .subtitle(file_display_name(&pending.source_path))
            .width(px(440.0))
            .theme(theme.clone())
            .density(density)
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| this.cancel_pending_frame_append(cx));
                }
            })
            .child(body)
            .action(cancel_btn)
            .action(confirm_btn);

        Some(
            ModalBackdrop::new("frame-append-backdrop")
                .on_dismiss(move |_, cx| {
                    view.update(cx, |this, cx| this.cancel_pending_frame_append(cx));
                })
                .theme(theme.clone())
                .child(modal)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{Frame as CoreFrame, Transform2D};

    fn sample_snapshot(key: &str, name: &str) -> FrameSnapshot {
        FrameSnapshot {
            frame_key: key.to_string(),
            frame_name: name.to_string(),
            frame: CoreFrame::new(320.0, 240.0),
            frame_transform: Transform2D::default(),
            members: Vec::new(),
            wires: Vec::new(),
            flow_targets: std::collections::BTreeMap::new(),
            assets: Vec::new(),
        }
    }

    #[test]
    fn pending_frame_append_selects_all_by_default_and_toggles() {
        let mut pending = PendingFrameAppend::new(
            PathBuf::from("sample.duckx"),
            vec![
                sample_snapshot("f1", "Frame 1"),
                sample_snapshot("f2", "Frame 2"),
                sample_snapshot("f3", "Frame 3"),
            ],
        );

        assert_eq!(pending.selected_count(), 3);
        assert!(pending.all_selected());
        assert!(pending.some_selected());

        pending.toggle(1);
        assert_eq!(pending.selected_count(), 2);
        assert!(!pending.all_selected());
        assert!(pending.some_selected());

        // Out-of-bounds index is a no-op.
        pending.toggle(99);
        assert_eq!(pending.selected_count(), 2);

        // Partial -> all when toggle_all is triggered.
        pending.toggle_all();
        assert_eq!(pending.selected_count(), 3);
        assert!(pending.all_selected());

        // All -> none -> all.
        pending.toggle_all();
        assert_eq!(pending.selected_count(), 0);
        assert!(!pending.all_selected());
        assert!(!pending.some_selected());

        pending.toggle_all();
        assert_eq!(pending.selected_count(), 3);
    }

    #[test]
    fn pending_frame_append_take_selected_preserves_order_and_reset_clears() {
        let mut pending = PendingFrameAppend::new(
            PathBuf::from("deck.duckx"),
            vec![
                sample_snapshot("f1", "First"),
                sample_snapshot("f2", "Second"),
                sample_snapshot("f3", "Third"),
            ],
        );
        pending.toggle(1);

        let (path, chosen) = pending.take_selected();
        assert_eq!(path, PathBuf::from("deck.duckx"));
        let keys: Vec<&str> = chosen.iter().map(|s| s.frame_key.as_str()).collect();
        assert_eq!(keys, vec!["f1", "f3"]);

        let mut state = FrameSyncState {
            pending_append: Some(PendingFrameAppend::new(
                PathBuf::from("deck.duckx"),
                vec![sample_snapshot("f1", "First")],
            )),
            ..Default::default()
        };
        assert!(state.has_pending_append());
        state.reset();
        assert!(!state.has_pending_append());
    }
}
