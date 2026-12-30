//! Session: a document plus the editing context that views it (ROADMAP 2.3).
//!
//! The two fields stay separate. Selection changes do not write the document,
//! and document edits do not change mode, tool, or camera.

use crate::ObjectId;
use crate::context::{Context, EditorMode, Selection, ToolKind, Viewport};
use crate::data::Document;
use crate::events::SessionEvent;
use crate::math::Vec2;
use crate::ops::{ActiveModalOp, CommittedEdit, History, ObjectDelta};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActiveBurst {
    Single(CommittedEdit, ObjectId),
    Multi(CommittedEdit, Vec<ObjectId>),
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveTransaction {
    pub(crate) label: Option<String>,
    pub(crate) epoch_before: u64,
    pub(crate) deltas: Vec<ObjectDelta>,
}

/// One open canvas and the view editing it.
#[derive(Debug)]
pub struct Session {
    pub(crate) document: Document,
    pub(crate) context: Context,
    pub(crate) history: History,
    pub(crate) modal: Option<ActiveModalOp>,
    /// Epoch of the document as it is now. Commits advance it; undo and redo restore it.
    pub(crate) epoch: u64,
    /// Next epoch a commit will take. It never goes backwards, so a new branch stays dirty.
    pub(crate) next_epoch: u64,
    /// Epoch last written to a package. Equal to [`Self::epoch`] when the document is saved.
    pub(crate) saved_epoch: u64,
    /// Latest single- or multi-object edit burst that may still coalesce into one undo step.
    pub(crate) active_burst: Option<ActiveBurst>,
    /// Open undo transaction grouping multiple operators into one undo entry.
    pub(crate) transaction: Option<ActiveTransaction>,
    pub(crate) event_recording: bool,
    pub(crate) events: Vec<SessionEvent>,
    /// In-session portable clipboard buffer (preserved across `replace_document` so
    /// copy-from-A -> open-B -> paste-into-B works in headless/MCP sessions).
    pub(crate) clipboard: Option<crate::clipboard::ClipboardBundle>,
}

impl Session {
    pub fn new(screen_size: Vec2) -> Self {
        Self {
            document: Document::new(),
            context: Context::new(Viewport::new(screen_size)),
            history: History::new(),
            modal: None,
            epoch: 0,
            next_epoch: 0,
            saved_epoch: 0,
            active_burst: None,
            transaction: None,
            event_recording: false,
            events: Vec::new(),
            clipboard: None,
        }
    }

    /// Returns the in-session clipboard bundle, if any.
    pub fn clipboard(&self) -> Option<&crate::clipboard::ClipboardBundle> {
        self.clipboard.as_ref()
    }

    /// Replaces or clears the in-session clipboard bundle.
    pub fn set_clipboard(&mut self, bundle: Option<crate::clipboard::ClipboardBundle>) {
        self.clipboard = bundle;
    }

    /// Current revision epoch of the document.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// True when the document differs from the last [`Self::mark_saved`] call.
    pub fn is_dirty(&self) -> bool {
        self.epoch != self.saved_epoch
    }

    /// Records the current document as matching the file on disk.
    pub fn mark_saved(&mut self) {
        self.saved_epoch = self.epoch;
    }

    /// Records a specific captured epoch as saved without hiding edits made after capture.
    pub fn mark_saved_at(&mut self, epoch: u64) {
        self.saved_epoch = epoch;
    }

    /// Marks the document dirty (for example after restoring a crash-recovery snapshot).
    pub fn mark_dirty(&mut self) {
        self.next_epoch += 1;
        self.epoch = self.next_epoch;
    }

    /// Replaces the document, drops history and the live gesture, and clears the selection.
    /// The camera, tool, and mode stay as they are.
    pub fn replace_document(&mut self, document: Document) {
        self.document = document;
        self.history = History::new();
        self.modal = None;
        self.context.selection_mut().clear();
        self.context.set_isolated_group(None);
        self.epoch = 0;
        self.next_epoch = 0;
        self.saved_epoch = 0;
        self.active_burst = None;
        self.transaction = None;
        self.push_event(SessionEvent::DocumentReplaced { epoch: 0 });
    }

    /// Stops the next text, path, draw, or line edit from folding into the previous one.
    pub fn break_text_burst(&mut self) {
        self.active_burst = None;
    }

    pub fn in_transaction(&self) -> bool {
        self.transaction.is_some()
    }

    pub fn set_event_recording(&mut self, enabled: bool) {
        self.event_recording = enabled;
        if !enabled {
            self.events.clear();
        }
    }

    pub fn event_recording(&self) -> bool {
        self.event_recording
    }

    pub fn drain_events(&mut self) -> Vec<SessionEvent> {
        std::mem::take(&mut self.events)
    }

    pub(crate) fn push_event(&mut self, event: SessionEvent) {
        if self.event_recording {
            self.events.push(event);
        }
    }

    fn emit_selection_changed(&mut self) {
        if self.event_recording {
            let selected = self.selection().iter().collect();
            self.events
                .push(SessionEvent::SelectionChanged { selected });
        }
    }

    pub(crate) fn matches_single_burst(&self, kind: CommittedEdit, id: ObjectId) -> bool {
        self.transaction.is_none()
            && matches!(self.active_burst, Some(ActiveBurst::Single(k, burst_id)) if k == kind && burst_id == id)
    }

    pub(crate) fn set_single_burst(&mut self, kind: CommittedEdit, id: ObjectId, coalesce: bool) {
        if coalesce && self.transaction.is_none() {
            self.active_burst = Some(ActiveBurst::Single(kind, id));
        } else {
            self.active_burst = None;
        }
    }

    pub(crate) fn matches_multi_burst(&self, kind: CommittedEdit, ids: &[ObjectId]) -> bool {
        self.transaction.is_none()
            && matches!(&self.active_burst, Some(ActiveBurst::Multi(k, burst_ids)) if *k == kind && burst_ids.as_slice() == ids)
    }

    pub(crate) fn set_multi_burst(
        &mut self,
        kind: CommittedEdit,
        ids: Vec<ObjectId>,
        coalesce: bool,
    ) {
        if coalesce && self.transaction.is_none() {
            self.active_burst = Some(ActiveBurst::Multi(kind, ids));
        } else {
            self.active_burst = None;
        }
    }

    pub(crate) fn clear_burst(&mut self) {
        self.active_burst = None;
    }

    pub(crate) fn clear_burst_unless(&mut self, kind: CommittedEdit) {
        let keep = match &self.active_burst {
            Some(ActiveBurst::Single(k, _)) | Some(ActiveBurst::Multi(k, _)) => *k == kind,
            None => false,
        };
        if !keep {
            self.active_burst = None;
        }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    #[cfg(test)]
    pub(crate) fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    pub fn context(&self) -> &Context {
        &self.context
    }

    pub fn context_mut(&mut self) -> &mut Context {
        &mut self.context
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    /// The gesture in progress, if one modal operator is active.
    pub fn active_modal(&self) -> Option<crate::ops::ModalKind> {
        self.modal.as_ref().map(ActiveModalOp::kind)
    }

    /// True while a modal translate gesture has spawned Alt-drag duplicates.
    pub fn modal_has_duplicates(&self) -> bool {
        matches!(
            self.modal.as_ref(),
            Some(ActiveModalOp::Translate(modal)) if modal.has_duplicates()
        )
    }

    /// True when the active modal can add/remove objects or mutate payload fields.
    pub fn modal_affects_structure_or_payload(&self) -> bool {
        match self.modal.as_ref() {
            Some(ActiveModalOp::PayloadEdit(_)) | Some(ActiveModalOp::Scale(_)) => true,
            Some(ActiveModalOp::Translate(modal)) => modal.has_duplicates(),
            Some(ActiveModalOp::Rotate(_)) | Some(ActiveModalOp::LineEndpoint(_)) | None => false,
        }
    }

    /// True when the active modal changes object geometry, rotation, scale, or membership.
    /// Pure single/multi-object translation without duplicates returns `false`.
    pub fn modal_affects_geometry(&self) -> bool {
        match self.modal.as_ref() {
            Some(ActiveModalOp::Scale(_))
            | Some(ActiveModalOp::Rotate(_))
            | Some(ActiveModalOp::LineEndpoint(_))
            | Some(ActiveModalOp::PayloadEdit(_)) => true,
            Some(ActiveModalOp::Translate(modal)) => modal.has_duplicates(),
            None => false,
        }
    }

    pub fn selection(&self) -> &Selection {
        self.context.selection()
    }

    pub fn set_mode(&mut self, mode: EditorMode) {
        self.context.set_mode(mode);
    }

    pub fn set_tool(&mut self, tool: ToolKind) {
        self.context.set_tool(tool);
    }

    pub fn isolated_group(&self) -> Option<ObjectId> {
        self.context.isolated_group()
    }

    /// Enters group-isolation editing for a canvas group or a node group.
    pub fn enter_group(&mut self, group_id: ObjectId) -> bool {
        if !crate::data::is_group(&self.document, group_id)
            && !crate::data::is_node_group(&self.document, group_id)
        {
            return false;
        }
        self.context.set_isolated_group(Some(group_id));
        self.clear_selection();
        true
    }

    /// Steps out one level of group isolation, selecting the exited group when still live.
    pub fn exit_group_level(&mut self) -> bool {
        let Some(gid) = self.context.isolated_group() else {
            return false;
        };
        let parent_group = self
            .document
            .object(gid)
            .and_then(|o| o.parent())
            .filter(|&p| {
                crate::data::is_group(&self.document, p)
                    || crate::data::is_node_group(&self.document, p)
            });
        self.context.set_isolated_group(parent_group);
        if self.document.object(gid).is_some() {
            self.select_only(gid);
        } else {
            self.clear_selection();
        }
        true
    }

    /// Exits group isolation completely back to the top-level canvas.
    pub fn exit_group_isolation(&mut self) -> bool {
        let Some(gid) = self.context.isolated_group() else {
            return false;
        };
        let outer = crate::data::edit_scope_chain(&self.document, gid)
            .into_iter()
            .next()
            .unwrap_or(gid);
        self.context.set_isolated_group(None);
        if self.document.object(outer).is_some() {
            self.select_only(outer);
        } else if self.document.object(gid).is_some() {
            self.select_only(gid);
        } else {
            self.clear_selection();
        }
        true
    }

    /// Selects only `id` when it is a live object.
    pub fn select_only(&mut self, id: ObjectId) -> bool {
        if self.document.object(id).is_none() {
            return false;
        }
        self.context.selection_mut().select_only(id);
        self.emit_selection_changed();
        true
    }

    /// Adds `id` to the end of the selection and makes it active.
    pub fn select_add(&mut self, id: ObjectId) -> bool {
        if self.document.object(id).is_none() {
            return false;
        }
        self.context.selection_mut().select_add(id);
        self.emit_selection_changed();
        true
    }

    pub fn deselect(&mut self, id: ObjectId) -> bool {
        let changed = self.context.selection_mut().deselect(id);
        if changed {
            self.emit_selection_changed();
        }
        changed
    }

    pub fn clear_selection(&mut self) {
        let was_empty = self.selection().is_empty();
        self.context.selection_mut().clear();
        if !was_empty {
            self.emit_selection_changed();
        }
    }

    /// Toggles `id` in the selection. Adding makes it active.
    pub fn select_toggle(&mut self, id: ObjectId) -> bool {
        if self.document.object(id).is_none() {
            return false;
        }
        if self.selection().contains(id) {
            self.deselect(id);
        } else {
            self.select_add(id);
        }
        true
    }

    /// Replaces the selection with the live ids, in the given order. The last one is active.
    pub fn select_set(&mut self, ids: impl IntoIterator<Item = ObjectId>) {
        self.context.selection_mut().clear();
        for id in ids {
            if self.document.object(id).is_some() {
                self.context.selection_mut().select_add(id);
            }
        }
        self.emit_selection_changed();
    }

    /// Sets or clears the Key Object among the current multi-selection.
    pub fn set_key_object(&mut self, id: Option<ObjectId>) -> bool {
        let changed = self.context.selection_mut().set_key(id);
        if changed {
            self.emit_selection_changed();
        }
        changed
    }

    /// Toggles `id` as the Key Object among the current multi-selection.
    pub fn toggle_key_object(&mut self, id: ObjectId) -> bool {
        let changed = self.context.selection_mut().toggle_key(id);
        if changed {
            self.emit_selection_changed();
        }
        changed
    }

    /// Appends live ids that are not already selected. New ids become active in order.
    pub fn select_extend(&mut self, ids: impl IntoIterator<Item = ObjectId>) {
        let mut changed = false;
        for id in ids {
            if self.document.object(id).is_some() && !self.selection().contains(id) {
                self.context.selection_mut().select_add(id);
                changed = true;
            }
        }
        if changed {
            self.emit_selection_changed();
        }
    }

    /// Removes an object and drops it from the selection.
    pub(crate) fn remove_object(&mut self, id: ObjectId) -> bool {
        if !self.document.remove_object(id) {
            return false;
        }
        self.context.selection_mut().deselect(id);
        self.sync_selection();
        true
    }

    /// Drops selection entries whose objects are gone and clears stale group isolation.
    pub fn sync_selection(&mut self) {
        let stale: Vec<ObjectId> = self
            .context
            .selection()
            .iter()
            .filter(|id| self.document.object(*id).is_none())
            .collect();
        for id in stale {
            self.context.selection_mut().deselect(id);
        }
        if let Some(gid) = self.context.isolated_group()
            && !crate::data::is_group(&self.document, gid)
            && !crate::data::is_node_group(&self.document, gid)
        {
            self.context.set_isolated_group(None);
        }
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new(Vec2::new(1280.0, 720.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::VectorPath;
    use crate::math::Transform2D;
    use crate::ops::{AddObject, NewObject};

    fn add_rect(session: &mut Session, name: &str) -> ObjectId {
        session
            .document_mut()
            .add_path(
                name,
                VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap()
    }

    #[test]
    fn select_and_deselect_keep_order_and_active() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = add_rect(&mut session, "a");
        let b = add_rect(&mut session, "b");
        let c = add_rect(&mut session, "c");

        assert!(session.select_only(a));
        assert!(session.select_add(b));
        assert!(session.select_add(c));
        assert_eq!(
            session.selection().iter().collect::<Vec<_>>(),
            vec![a, b, c]
        );
        assert_eq!(session.selection().active(), Some(c));

        assert!(session.deselect(b));
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![a, c]);
        assert_eq!(session.selection().active(), Some(c));

        assert!(session.deselect(c));
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![a]);
        assert_eq!(session.selection().active(), Some(a));

        assert!(session.deselect(a));
        assert!(session.selection().is_empty());
        assert_eq!(session.selection().active(), None);
        assert_eq!(session.document().object_count(), 3);
    }

    #[test]
    fn reselect_moves_the_id_to_the_end() {
        let mut session = Session::default();
        let a = add_rect(&mut session, "a");
        let b = add_rect(&mut session, "b");
        session.select_only(a);
        session.select_add(b);
        session.select_add(a);
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![b, a]);
        assert_eq!(session.selection().active(), Some(a));
    }

    #[test]
    fn select_set_replaces_and_extend_keeps_existing_order() {
        let mut session = Session::default();
        let a = add_rect(&mut session, "a");
        let b = add_rect(&mut session, "b");
        let c = add_rect(&mut session, "c");

        session.select_set([c, a]);
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![c, a]);
        assert_eq!(session.selection().active(), Some(a));

        session.select_extend([a, b]);
        assert_eq!(
            session.selection().iter().collect::<Vec<_>>(),
            vec![c, a, b]
        );
        assert_eq!(session.selection().active(), Some(b));

        assert!(session.select_toggle(a));
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![c, b]);
        assert!(session.select_toggle(a));
        assert_eq!(session.selection().active(), Some(a));
    }

    #[test]
    fn missing_object_does_not_enter_the_selection() {
        let mut session = Session::default();
        let live = add_rect(&mut session, "live");
        session.select_only(live);
        let missing = ObjectId::from_parts(4, 1).unwrap();
        assert!(!session.select_add(missing));
        assert!(!session.select_only(missing));
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![live]);
    }

    #[test]
    fn remove_object_drops_it_and_promotes_the_previous_active() {
        let mut session = Session::default();
        let a = add_rect(&mut session, "a");
        let b = add_rect(&mut session, "b");
        session.select_only(a);
        session.select_add(b);
        assert!(session.remove_object(b));
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![a]);
        assert_eq!(session.selection().active(), Some(a));
        assert!(session.document().object(b).is_none());
    }

    #[test]
    fn saved_epoch_tracks_undo_redo_and_a_diverging_edit() {
        let mut session = Session::default();
        assert!(!session.is_dirty());
        assert!(
            session
                .exec(AddObject {
                    name: "a".into(),
                    object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
                    transform: Transform2D::IDENTITY,
                    parent: None,
                })
                .is_done()
        );
        assert!(session.is_dirty());
        session.mark_saved();
        assert!(!session.is_dirty());

        assert!(session.undo());
        assert!(session.is_dirty());
        assert!(session.redo());
        assert!(!session.is_dirty());

        assert!(session.undo());
        assert!(
            session
                .exec(AddObject {
                    name: "b".into(),
                    object: NewObject::Path(VectorPath::rectangle(4.0, 4.0, 0.0)),
                    transform: Transform2D::IDENTITY,
                    parent: None,
                })
                .is_done()
        );
        assert!(session.is_dirty());
        let tool = session.context().tool();
        session.replace_document(Document::new());
        assert!(!session.is_dirty());
        assert!(session.history().is_empty());
        assert!(session.selection().is_empty());
        assert_eq!(session.document().object_count(), 0);
        assert_eq!(session.context().tool(), tool);
    }

    #[test]
    fn mark_saved_at_preserves_dirty_flag_for_newer_edits_and_mark_dirty_flags_clean_doc() {
        let mut session = Session::default();
        assert_eq!(session.epoch(), 0);
        assert!(!session.is_dirty());

        session.mark_dirty();
        assert!(session.is_dirty());
        let recovered_epoch = session.epoch();

        // Capture epoch before an edit lands mid-save.
        assert!(
            session
                .exec(AddObject {
                    name: "a".into(),
                    object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
                    transform: Transform2D::IDENTITY,
                    parent: None,
                })
                .is_done()
        );
        let newer_epoch = session.epoch();
        assert_ne!(newer_epoch, recovered_epoch);

        session.mark_saved_at(recovered_epoch);
        assert!(session.is_dirty());

        session.mark_saved_at(newer_epoch);
        assert!(!session.is_dirty());
    }

    #[test]
    fn mode_and_tool_live_on_the_context() {
        let mut session = Session::default();
        session.set_mode(EditorMode::EditText);
        session.set_tool(ToolKind::Text);
        assert_eq!(session.context().mode(), EditorMode::EditText);
        assert_eq!(session.context().tool(), ToolKind::Text);
        assert_eq!(session.document().object_count(), 0);
    }

    #[test]
    fn group_isolation_scope_hierarchy_hit_test_and_sync_cleanup() {
        use crate::data::{
            group_chain, is_descendant_of_group, is_in_group_subtree, promote_in_scope,
            resolve_in_scope,
        };
        use crate::ops::{GroupObjects, OpResult, UngroupObjects};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(a) = session.exec(AddObject {
            name: "A".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add A");
        };
        let OpResult::Done(b) = session.exec(AddObject {
            name: "B".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(60.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add B");
        };
        let OpResult::Done(c) = session.exec(AddObject {
            name: "C".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(140.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add C");
        };
        let OpResult::Done(outside) = session.exec(AddObject {
            name: "Outside".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(300.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add Outside");
        };

        let OpResult::Done(inner) = session.exec(GroupObjects { ids: vec![a, b] }) else {
            panic!("inner group");
        };
        let OpResult::Done(outer) = session.exec(GroupObjects {
            ids: vec![inner, c],
        }) else {
            panic!("outer group");
        };

        let doc = session.document();
        assert_eq!(group_chain(doc, inner), vec![outer, inner]);
        assert!(is_descendant_of_group(doc, a, outer));
        assert!(is_descendant_of_group(doc, a, inner));
        assert!(is_in_group_subtree(doc, outer, outer));
        assert!(!is_in_group_subtree(doc, outside, outer));

        assert_eq!(resolve_in_scope(doc, a, None), Some(outer));
        assert_eq!(resolve_in_scope(doc, a, Some(outer)), Some(inner));
        assert_eq!(resolve_in_scope(doc, a, Some(inner)), Some(a));
        assert_eq!(resolve_in_scope(doc, outside, Some(outer)), None);
        assert_eq!(
            promote_in_scope(doc, [a, b, c, outside], Some(outer)),
            vec![inner, c]
        );

        assert_eq!(doc.hit_test(Vec2::new(10.0, 10.0)), Some(outer));
        assert_eq!(
            doc.hit_test_in_scope(Vec2::new(10.0, 10.0), Some(outer)),
            Some(inner)
        );
        assert_eq!(
            doc.hit_test_in_scope(Vec2::new(10.0, 10.0), Some(inner)),
            Some(a)
        );
        assert_eq!(
            doc.hit_test_in_scope(Vec2::new(310.0, 10.0), Some(outer)),
            None
        );

        assert!(!session.enter_group(a));
        assert!(session.enter_group(outer));
        assert_eq!(session.isolated_group(), Some(outer));
        assert!(session.selection().is_empty());

        assert!(session.enter_group(inner));
        assert_eq!(session.isolated_group(), Some(inner));

        assert!(session.exit_group_level());
        assert_eq!(session.isolated_group(), Some(outer));
        assert_eq!(session.selection().active(), Some(inner));

        assert!(session.enter_group(inner));
        assert!(session.exit_group_isolation());
        assert_eq!(session.isolated_group(), None);
        assert_eq!(session.selection().active(), Some(outer));

        // Ungrouping an isolated group clears stale isolation via sync_selection.
        assert!(session.enter_group(inner));
        assert!(session.exec(UngroupObjects { id: inner }).is_done());
        assert_eq!(session.isolated_group(), None);
    }
}
