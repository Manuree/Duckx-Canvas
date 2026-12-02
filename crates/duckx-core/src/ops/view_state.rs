//! Narrow non-history view/runtime state setters on [`Session`].
//!
//! These methods update transient UI-driven view fields stored on payloads
//! (scroll offsets, timeline zoom, measured font metrics, scan summaries)
//! without pushing an Undo entry or advancing [`Session::epoch`].

use std::collections::HashMap;
use std::sync::Arc;

use crate::ObjectId;
use crate::data::{CopyFilesNodeStatus, CopyFilesSummaryStatus, Payload, PipState};
use crate::host::TextMeasurer;
use crate::math::Vec2;
use crate::session::Session;

/// Transient runtime/UI state fields for [`crate::data::CopyFiles`] that can
/// be synchronized via [`Session::sync_copy_files_runtime_state`] without
/// recording an undo entry or overwriting persisted configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyFilesRuntimePatch {
    pub from_summary_status: Option<CopyFilesSummaryStatus>,
    pub last_scan_at: Option<u64>,
    pub scroll_y: f32,
    pub from_name_column_width: f32,
    pub modal_position: Option<Vec2>,
    pub selected_paths: Vec<Arc<str>>,
    pub from_folder_expansion_overrides: Vec<Arc<str>>,
    pub to_folder_expansion_overrides: Vec<Arc<str>>,
}

impl Session {
    fn is_payload_locked_by_modal(&self, id: ObjectId) -> bool {
        self.modal_payload_baseline()
            .is_some_and(|(modal_id, _)| modal_id == id)
    }

    /// Sets the horizontal scroll offset of a [`ScheduledTasks`] card without history.
    pub fn set_scheduled_tasks_scroll_x(&mut self, id: ObjectId, scroll_x: f32) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::ScheduledTasks(mut grid)) = self.document.object_payload(id) else {
            return false;
        };
        let next = scroll_x.clamp(0.0, grid.max_scroll_x());
        if (grid.scroll_x - next).abs() <= f32::EPSILON {
            return false;
        }
        grid.scroll_x = next;
        self.document
            .replace_payload(id, Payload::ScheduledTasks(grid))
    }

    /// Scrolls a [`ScheduledTasks`] timeline horizontally by `delta_local` without history.
    pub fn scroll_scheduled_tasks_by(&mut self, id: ObjectId, delta_local: f32) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::ScheduledTasks(mut grid)) = self.document.object_payload(id) else {
            return false;
        };
        if !grid.scroll_by_local(delta_local) {
            return false;
        }
        self.document
            .replace_payload(id, Payload::ScheduledTasks(grid))
    }

    /// Zooms a [`ScheduledTasks`] timeline around `focus_x` without history.
    pub fn zoom_scheduled_tasks_at(&mut self, id: ObjectId, focus_x: f32, zoom_in: bool) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::ScheduledTasks(mut grid)) = self.document.object_payload(id) else {
            return false;
        };
        grid.zoom_timeline_at(focus_x, zoom_in);
        self.document
            .replace_payload(id, Payload::ScheduledTasks(grid))
    }

    /// Updates measured monospace cell dimensions on an [`AsciiArtboard`] without history.
    pub fn sync_ascii_cell_metrics(
        &mut self,
        id: ObjectId,
        cell_width: f32,
        cell_height: f32,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::AsciiArtboard(mut ascii)) = self.document.object_payload(id) else {
            return false;
        };
        if !ascii.sync_cell_metrics(cell_width, cell_height) {
            return false;
        }
        self.document
            .replace_payload(id, Payload::AsciiArtboard(ascii))
    }

    /// Updates a [`NodePayload`]'s measured card height (from UI layout) without history or epoch bump.
    pub fn set_node_measured_height(&mut self, id: ObjectId, height: f32) -> bool {
        if self.is_payload_locked_by_modal(id) || !height.is_finite() {
            return false;
        }
        let Some(Payload::Node(mut node)) = self.document.object_payload(id) else {
            return false;
        };
        if node.height_locked {
            return false;
        }
        let clamped = height.clamp(24.0, 2000.0);
        if (node.height - clamped).abs() <= 0.5 {
            return false;
        }
        node.height = clamped;
        self.document.replace_payload(id, Payload::Node(node))
    }

    /// Updates persisted PIP window state on an [`crate::Image`] without history or epoch bump.
    pub fn set_image_pip_state(&mut self, id: ObjectId, pip_state: Option<PipState>) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::Image(mut image)) = self.document.object_payload(id) else {
            return false;
        };
        let next = pip_state.map(PipState::sanitized);
        if image.pip_state == next {
            return false;
        }
        image.pip_state = next;
        self.document.replace_payload(id, Payload::Image(image))
    }

    /// Measures and updates monospace cell metrics across all unlocked [`AsciiArtboard`] objects.
    pub fn sync_all_ascii_metrics(&mut self, measurer: &mut impl TextMeasurer) -> usize {
        let mut cache: HashMap<u32, Vec2> = HashMap::new();
        let mut updates = Vec::new();
        for (id, object) in self.document.iter_objects() {
            if self.is_payload_locked_by_modal(id) {
                continue;
            }
            if let Some(Payload::AsciiArtboard(ascii)) = self.document.payload(object.payload()) {
                let key = ascii.font_size.to_bits();
                let cell = *cache
                    .entry(key)
                    .or_insert_with(|| measurer.measure_monospace_cell(ascii.font_size));
                if (ascii.cell_width - cell.x).abs() > 0.01
                    || (ascii.cell_height - cell.y).abs() > 0.01
                {
                    updates.push((id, cell.x, cell.y));
                }
            }
        }
        let mut synced = 0usize;
        for (id, cell_width, cell_height) in updates {
            if self.sync_ascii_cell_metrics(id, cell_width, cell_height) {
                synced += 1;
            }
        }
        synced
    }

    /// Sets and clamps the vertical preview scroll offset on a [`CopyFiles`] card without history.
    pub fn set_copy_files_scroll_y(
        &mut self,
        id: ObjectId,
        scroll_y: f32,
        visible_count: usize,
        has_filter_row: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        let before = cf.scroll_y;
        cf.scroll_y = scroll_y;
        cf.clamp_scroll_y(visible_count, has_filter_row);
        if (cf.scroll_y - before).abs() <= f32::EPSILON {
            return false;
        }
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Clamps the vertical preview scroll offset on a [`CopyFiles`] card without history.
    pub fn clamp_copy_files_scroll_y(
        &mut self,
        id: ObjectId,
        visible_count: usize,
        has_filter_row: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        let before = cf.scroll_y;
        cf.clamp_scroll_y(visible_count, has_filter_row);
        if (cf.scroll_y - before).abs() <= f32::EPSILON {
            return false;
        }
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Sets the preview status filter and clamps scroll on a [`CopyFiles`] card without history.
    pub fn set_copy_files_status_filter(
        &mut self,
        id: ObjectId,
        status_filter: Option<CopyFilesNodeStatus>,
        visible_count: usize,
        has_filter_row: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        cf.status_filter = status_filter;
        cf.clamp_scroll_y(visible_count, has_filter_row);
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Updates FROM-side folder expansion overrides and clamps scroll on a [`CopyFiles`] card without history.
    pub fn set_copy_files_folder_expansion(
        &mut self,
        id: ObjectId,
        from_folder_expansion_overrides: Vec<Arc<str>>,
        visible_count: usize,
        has_filter_row: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        cf.from_folder_expansion_overrides = from_folder_expansion_overrides;
        cf.clamp_scroll_y(visible_count, has_filter_row);
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Updates scan summary badge and timestamp on a [`CopyFiles`] card without history.
    pub fn set_copy_files_scan_summary(
        &mut self,
        id: ObjectId,
        from_summary_status: Option<CopyFilesSummaryStatus>,
        last_scan_at: Option<u64>,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        cf.from_summary_status = from_summary_status;
        cf.last_scan_at = last_scan_at;
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Synchronizes transient runtime [`crate::data::CopyFiles`] state without
    /// pushing an undo step or touching persisted paths/mode/metrics.
    pub fn sync_copy_files_runtime_state(
        &mut self,
        id: ObjectId,
        patch: CopyFilesRuntimePatch,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        cf.from_summary_status = patch.from_summary_status;
        cf.last_scan_at = patch.last_scan_at;
        cf.scroll_y = patch.scroll_y;
        cf.from_name_column_width = patch.from_name_column_width;
        cf.modal_position = patch.modal_position;
        cf.selected_paths = patch.selected_paths;
        cf.from_folder_expansion_overrides = patch.from_folder_expansion_overrides;
        cf.to_folder_expansion_overrides = patch.to_folder_expansion_overrides;
        cf.ensure_layout();
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }
}

#[cfg(test)]
mod tests {
    use crate::data::{
        AsciiArtboard, CopyFiles, CopyFilesNodeStatus, CopyFilesSummaryStatus, ScheduledTasks,
    };
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, CommittedEdit, NewObject, OpResult};
    use crate::{Payload, Session};

    #[test]
    fn scheduled_tasks_view_state_methods_do_not_record_history_or_advance_epoch() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut grid = ScheduledTasks::new();
        grid.time_zoom = 1.8;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "sched".into(),
            object: NewObject::ScheduledTasks(grid),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add scheduled");
        };
        let epoch_before = session.epoch();
        let history_before = session.history().len();

        assert!(session.set_scheduled_tasks_scroll_x(id, 40.0));
        assert!(!session.set_scheduled_tasks_scroll_x(id, 40.0));
        assert!(session.scroll_scheduled_tasks_by(id, -10.0));
        assert!(session.zoom_scheduled_tasks_at(id, 100.0, false));
        assert_eq!(session.epoch(), epoch_before);
        assert_eq!(session.history().len(), history_before);

        assert!(
            session
                .invoke_payload_edit(id, CommittedEdit::ScheduledTasks)
                .is_done()
        );
        assert!(!session.set_scheduled_tasks_scroll_x(id, 0.0));
        assert!(!session.scroll_scheduled_tasks_by(id, 5.0));
        assert!(!session.zoom_scheduled_tasks_at(id, 50.0, true));
        assert!(session.modal_cancel().is_done());
    }

    #[test]
    fn ascii_and_copy_files_view_state_methods_skip_history_and_respect_modal_lock() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(ascii_id) = session.exec(AddObject {
            name: "ascii".into(),
            object: NewObject::AsciiArtboard(AsciiArtboard::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ascii");
        };
        let OpResult::Done(cf_id) = session.exec(AddObject {
            name: "cf".into(),
            object: NewObject::CopyFiles(CopyFiles::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add copy files");
        };
        let epoch_before = session.epoch();
        let history_before = session.history().len();

        assert!(session.sync_ascii_cell_metrics(ascii_id, 11.5, 21.5));
        assert!(!session.sync_ascii_cell_metrics(ascii_id, 11.5, 21.5));
        assert!(session.set_copy_files_status_filter(
            cf_id,
            Some(CopyFilesNodeStatus::Modified),
            50,
            true,
        ));
        assert!(session.set_copy_files_scroll_y(cf_id, 20.0, 50, true));
        assert!(session.set_copy_files_folder_expansion(cf_id, vec!["src".into()], 50, true));
        assert!(session.set_copy_files_scan_summary(
            cf_id,
            Some(CopyFilesSummaryStatus::Modified),
            Some(12345),
        ));
        assert!(!session.clamp_copy_files_scroll_y(cf_id, 50, true));
        let Some(Payload::CopyFiles(existing_cf)) = session.document().object_payload(cf_id) else {
            panic!("copy files");
        };
        let original_from_path = existing_cf.from_path.clone();
        assert!(session.sync_copy_files_runtime_state(
            cf_id,
            super::CopyFilesRuntimePatch {
                from_summary_status: existing_cf.from_summary_status,
                last_scan_at: Some(99999),
                scroll_y: existing_cf.scroll_y,
                from_name_column_width: existing_cf.from_name_column_width,
                modal_position: existing_cf.modal_position,
                selected_paths: vec!["a.txt".into()],
                from_folder_expansion_overrides:
                    existing_cf.from_folder_expansion_overrides.clone(),
                to_folder_expansion_overrides: existing_cf.to_folder_expansion_overrides.clone(),
            },
        ));
        let Some(Payload::CopyFiles(updated_cf)) = session.document().object_payload(cf_id) else {
            panic!("copy files");
        };
        assert_eq!(updated_cf.last_scan_at, Some(99999));
        assert_eq!(updated_cf.selected_paths, vec!["a.txt".into()]);
        assert_eq!(updated_cf.from_path, original_from_path);

        assert_eq!(session.epoch(), epoch_before);
        assert_eq!(session.history().len(), history_before);

        assert!(
            session
                .invoke_payload_edit(ascii_id, CommittedEdit::AsciiArtboard)
                .is_done()
        );
        assert!(!session.sync_ascii_cell_metrics(ascii_id, 13.0, 23.0));
        assert!(session.modal_cancel().is_done());

        let OpResult::Done(node_id) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Node(crate::NodePayload::new(crate::NodeKind::ImageOutput)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add node");
        };
        let ep = session.epoch();
        let h_len = session.history().len();
        assert!(session.set_node_measured_height(node_id, 212.0));
        assert!(!session.set_node_measured_height(node_id, 212.2));
        assert_eq!(session.epoch(), ep);
        assert_eq!(session.history().len(), h_len);

        let Some(Payload::Node(mut locked)) = session.document().object_payload(node_id) else {
            panic!("node");
        };
        locked.set_frame_size(320.0, 180.0);
        let locked_height = locked.height;
        assert!(
            session
                .document_mut()
                .replace_payload(node_id, Payload::Node(locked))
        );
        assert!(!session.set_node_measured_height(node_id, 480.0));
        let Some(Payload::Node(still)) = session.document().object_payload(node_id) else {
            panic!("node");
        };
        assert!(still.height_locked);
        assert!((still.height - locked_height).abs() < 1e-3);
        assert_eq!(session.epoch(), ep);
        assert_eq!(session.history().len(), h_len);
    }

    #[test]
    fn image_pip_state_setter_sanitizes_skips_history_and_respects_modal_lock() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(image_id) = session.exec(AddObject {
            name: "img".into(),
            object: NewObject::Image {
                width: 120.0,
                height: 80.0,
                bytes: b"png-bytes".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        let epoch_before = session.epoch();
        let history_before = session.history().len();

        let state = crate::PipState {
            position: Vec2::new(f32::NAN, 42.0),
            scale: 12.0,
            opacity: 0.01,
            locked: true,
            flipped_h: true,
        };
        assert!(session.set_image_pip_state(image_id, Some(state)));
        assert!(!session.set_image_pip_state(image_id, Some(state)));
        assert_eq!(session.epoch(), epoch_before);
        assert_eq!(session.history().len(), history_before);

        let Some(Payload::Image(img)) = session.document().object_payload(image_id) else {
            panic!("expected image");
        };
        let stored = img.pip_state.expect("pip_state stored");
        assert_eq!(stored.position, Vec2::new(0.0, 42.0));
        assert_eq!(stored.scale, crate::PipState::MAX_SCALE);
        assert_eq!(stored.opacity, crate::PipState::MIN_OPACITY);
        assert!(stored.locked);
        assert!(stored.flipped_h);

        assert!(
            session
                .invoke_payload_edit(image_id, CommittedEdit::Image)
                .is_done()
        );
        assert!(!session.set_image_pip_state(image_id, None));
        assert!(session.modal_cancel().is_done());
    }
}
