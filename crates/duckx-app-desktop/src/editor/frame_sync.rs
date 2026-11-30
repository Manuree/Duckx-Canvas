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

use super::*;
use crate::file_ops::file_display_name;

/// Frame sync run state. Frame sync has no popovers of its own: `reset` drops
/// any in-flight run when the document goes away.
#[derive(Default)]
pub(crate) struct FrameSyncState {
    epoch: u64,
    busy: bool,
}

impl FrameSyncState {
    pub(crate) fn close_popovers(&mut self) {}

    pub(crate) fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.busy = false;
    }
}

/// First frame in `document`, preferring the one recorded under `key`.
fn find_frame(document: &Document, key: Option<&str>) -> Option<ObjectId> {
    if let Some(key) = key
        && let Some((id, _)) = document.iter_objects().find(|(_, object)| object.key() == key)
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
    /// Appends every frame of a chosen `.duckx` file as one undo step.
    pub(crate) fn append_frames_from_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.frame_sync.busy {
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
                    prompt: Some("Append frames from .duckx".into()),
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
            TaskKind::DocumentIo,
            "package-import",
            format!("Reading {}", file_display_name(&path)),
            None,
            None,
            false,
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
                        this.append_package_frames(package, path, cx);
                    }
                    Err(err) => {
                        this.tasks.fail(task_id, err.clone());
                        this.show_toast(
                            SnackbarKind::Error,
                            format!("Append failed: {err}"),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn append_package_frames(&mut self, package: LoadedPackage, path: PathBuf, cx: &mut Context<Self>) {
        let frames: Vec<ObjectId> = package
            .document
            .iter_objects()
            .map(|(id, _)| id)
            .filter(|id| matches!(package.document.object_payload(*id), Some(Payload::Frame(_))))
            .collect();
        let snapshots: Vec<FrameSnapshot> = frames
            .iter()
            .filter_map(|id| FrameSnapshot::capture(&package.document, *id))
            .collect();
        if snapshots.is_empty() {
            self.show_toast(SnackbarKind::Warning, "No frames found", cx);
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
        let OpResult::Done(imported) = self.session.exec(ImportFrames {
            items,
            source_path,
        }) else {
            self.show_toast(SnackbarKind::Error, "Append failed", cx);
            return;
        };
        let count = imported.len();
        self.session.set_mode(EditorMode::Object);
        self.session.set_tool(ToolKind::Select);
        self.show_toast(
            SnackbarKind::Info,
            format!("Appended {count} frame{}", if count == 1 { "" } else { "s" }),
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
        if self.frame_sync.busy || !is_frame(self.session.document(), frame_id) {
            return;
        }
        self.frame_sync.busy = true;
        let epoch = self.frame_sync.epoch;
        let rx = self.show_dialog(
            DialogSpec::new("Update From")
                .message("Update this frame from its source .duckx file?")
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
                        this.merge_frame_from_path(path, frame_id, Some(link.frame_key), mode, window, cx);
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
                    prompt: Some("Frame source .duckx".into()),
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
                        Some(path) => this.merge_frame_from_path(path, frame_id, None, mode, window, cx),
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
            TaskKind::DocumentIo,
            "refresh",
            format!("Reading {}", file_display_name(&path)),
            None,
            None,
            false,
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
                    this.show_toast(SnackbarKind::Warning, "No frames found", cx);
                    return;
                };
                let Some(snapshot) = FrameSnapshot::capture(&package.document, source_id) else {
                    this.show_toast(SnackbarKind::Warning, "No frames found", cx);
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
                    format!("Frame updated ({count} change{})", if count == 1 { "" } else { "s" }),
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
        if self.frame_sync.busy || !is_frame(self.session.document(), frame_id) {
            return;
        }
        self.frame_sync.busy = true;
        let epoch = self.frame_sync.epoch;
        let rx = self.show_dialog(
            DialogSpec::new("Update To")
                .message("Update the linked .duckx file from this frame?")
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
                        this.write_frame_to_path(path, frame_id, Some(link.frame_key), mode, window, cx);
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
                    prompt: Some("Write frame to .duckx".into()),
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
                        Some(path) => this.write_frame_to_path(path, frame_id, None, mode, window, cx),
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
            self.show_toast(
                SnackbarKind::Error,
                "Pick a different file to update",
                cx,
            );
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
            TaskKind::DocumentIo,
            "package-export",
            format!("Writing {}", file_display_name(&path)),
            None,
            None,
            false,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        self.request_task_pump(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut package =
                        load_duckx_path(&path_bg).map_err(|err| err.to_string())?;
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
                        this.show_toast(SnackbarKind::Info, "Frame written", cx);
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
}
