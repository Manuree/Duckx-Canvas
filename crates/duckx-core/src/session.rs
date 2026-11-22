//! Session: a document plus the editing context that views it (ROADMAP 2.3).
//!
//! The two fields stay separate. Selection changes do not write the document,
//! and document edits do not change mode, tool, or camera.

use crate::ObjectId;
use crate::context::{Context, EditorMode, Selection, ToolKind, Viewport};
use crate::data::Document;
use crate::math::Vec2;
use crate::ops::{ActiveModalOp, History};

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
    /// Object whose latest [`crate::CommittedEdit::Text`] step may still be amended.
    pub(crate) text_burst: Option<ObjectId>,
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
            text_burst: None,
        }
    }

    /// True when the document differs from the last [`Self::mark_saved`] call.
    pub fn is_dirty(&self) -> bool {
        self.epoch != self.saved_epoch
    }

    /// Records the current document as matching the file on disk.
    pub fn mark_saved(&mut self) {
        self.saved_epoch = self.epoch;
    }

    /// Replaces the document, drops history and the live gesture, and clears the selection.
    /// The camera, tool, and mode stay as they are.
    pub fn replace_document(&mut self, document: Document) {
        self.document = document;
        self.history = History::new();
        self.modal = None;
        self.context.selection_mut().clear();
        self.epoch = 0;
        self.next_epoch = 0;
        self.saved_epoch = 0;
        self.text_burst = None;
    }

    /// Stops the next text edit from folding into the previous one.
    pub fn break_text_burst(&mut self) {
        self.text_burst = None;
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Document {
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

    pub fn selection(&self) -> &Selection {
        self.context.selection()
    }

    pub fn set_mode(&mut self, mode: EditorMode) {
        self.context.set_mode(mode);
    }

    pub fn set_tool(&mut self, tool: ToolKind) {
        self.context.set_tool(tool);
    }

    /// Selects only `id` when it is a live object.
    pub fn select_only(&mut self, id: ObjectId) -> bool {
        if self.document.object(id).is_none() {
            return false;
        }
        self.context.selection_mut().select_only(id);
        true
    }

    /// Adds `id` to the end of the selection and makes it active.
    pub fn select_add(&mut self, id: ObjectId) -> bool {
        if self.document.object(id).is_none() {
            return false;
        }
        self.context.selection_mut().select_add(id);
        true
    }

    pub fn deselect(&mut self, id: ObjectId) -> bool {
        self.context.selection_mut().deselect(id)
    }

    pub fn clear_selection(&mut self) {
        self.context.selection_mut().clear();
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
        self.clear_selection();
        for id in ids {
            if self.document.object(id).is_some() {
                self.context.selection_mut().select_add(id);
            }
        }
    }

    /// Appends live ids that are not already selected. New ids become active in order.
    pub fn select_extend(&mut self, ids: impl IntoIterator<Item = ObjectId>) {
        for id in ids {
            if self.document.object(id).is_some() && !self.selection().contains(id) {
                self.context.selection_mut().select_add(id);
            }
        }
    }

    /// Removes an object and drops it from the selection.
    pub fn remove_object(&mut self, id: ObjectId) -> bool {
        if !self.document.remove_object(id) {
            return false;
        }
        self.context.selection_mut().deselect(id);
        self.sync_selection();
        true
    }

    /// Drops selection entries whose objects are gone.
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
    fn mode_and_tool_live_on_the_context() {
        let mut session = Session::default();
        session.set_mode(EditorMode::EditText);
        session.set_tool(ToolKind::Text);
        assert_eq!(session.context().mode(), EditorMode::EditText);
        assert_eq!(session.context().tool(), ToolKind::Text);
        assert_eq!(session.document().object_count(), 0);
    }
}
