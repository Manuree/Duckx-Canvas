//! Per-object undo and redo (ROADMAP 2.5).
//!
//! A commit stores deltas for the objects it changed. Undo and redo apply
//! those records in place. Image bytes stay in the asset store's `Arc`.

use crate::data::{Connection, Document, ObjectState, Payload};
use crate::math::Transform2D;
use crate::session::Session;
use crate::{ConnectionId, ObjectId};

/// A finished edit that should become one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommittedEdit {
    ObjectAdd,
    ObjectDelete,
    ObjectDuplicate,
    ZOrder,
    TransformTranslate,
    TransformScale,
    TransformRotate,
    Connect,
    Disconnect,
    /// Text content or style. Consecutive edits of one object can amend this step.
    Text,
    /// Anchor or handle edit on a path. One drag is one step.
    Path,
}

/// One object's before/after record inside a commit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ObjectDelta {
    Add {
        id: ObjectId,
        state: ObjectState,
    },
    Remove {
        id: ObjectId,
        state: ObjectState,
    },
    Transform {
        id: ObjectId,
        before: Transform2D,
        after: Transform2D,
    },
    Parent {
        id: ObjectId,
        before: Option<ObjectId>,
        after: Option<ObjectId>,
    },
    ZIndex {
        id: ObjectId,
        before: i32,
        after: i32,
    },
    Connect {
        id: ConnectionId,
        connection: Connection,
    },
    Disconnect {
        id: ConnectionId,
        connection: Connection,
    },
    /// Full payload replacement. `before` is what undo writes back.
    Payload {
        id: ObjectId,
        before: Payload,
        after: Payload,
    },
}

impl ObjectDelta {
    fn id(&self) -> ObjectId {
        match self {
            ObjectDelta::Add { id, .. }
            | ObjectDelta::Remove { id, .. }
            | ObjectDelta::Transform { id, .. }
            | ObjectDelta::Parent { id, .. }
            | ObjectDelta::ZIndex { id, .. } => *id,
            ObjectDelta::Connect { connection, .. }
            | ObjectDelta::Disconnect { connection, .. } => connection.to_object,
            ObjectDelta::Payload { id, .. } => *id,
        }
    }

    pub(crate) fn retained_payload(&self) -> Option<Payload> {
        match self {
            ObjectDelta::Add { state, .. } | ObjectDelta::Remove { state, .. } => {
                Some(state.payload.clone())
            }
            ObjectDelta::Transform { .. }
            | ObjectDelta::Parent { .. }
            | ObjectDelta::ZIndex { .. }
            | ObjectDelta::Connect { .. }
            | ObjectDelta::Disconnect { .. }
            | ObjectDelta::Payload { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Change {
    kind: CommittedEdit,
    deltas: Vec<ObjectDelta>,
    /// Document epoch before this commit. Undo restores it.
    epoch_before: u64,
    /// Document epoch after this commit. Redo restores it.
    epoch_after: u64,
}

/// Undo stack plus the redo stack cleared by the next new commit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    undo: Vec<Change>,
    redo: Vec<Change>,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.undo.len()
    }

    pub fn is_empty(&self) -> bool {
        self.undo.is_empty()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn edits(&self) -> impl Iterator<Item = CommittedEdit> + '_ {
        self.undo.iter().map(|change| change.kind)
    }

    pub fn last_edit(&self) -> Option<CommittedEdit> {
        self.undo.last().map(|change| change.kind)
    }

    /// Object ids in the newest undo step, in delta order.
    pub fn object_ids(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.undo
            .last()
            .into_iter()
            .flat_map(|change| change.deltas.iter().map(ObjectDelta::id))
    }

    pub(crate) fn push_undo(&mut self, change: Change) {
        self.undo.push(change);
    }

    pub(crate) fn pop_undo(&mut self) -> Option<Change> {
        self.undo.pop()
    }

    pub(crate) fn push_redo(&mut self, change: Change) {
        self.redo.push(change);
    }

    pub(crate) fn pop_redo(&mut self) -> Option<Change> {
        self.redo.pop()
    }

    pub(crate) fn take_redo(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.redo)
    }
}

impl Session {
    pub(crate) fn commit(&mut self, kind: CommittedEdit, deltas: Vec<ObjectDelta>) {
        if kind != CommittedEdit::Text {
            self.text_burst = None;
        }
        self.discard_redo();
        let change = self.change(kind, deltas);
        retain_change(&mut self.document, &change);
        self.history.push_undo(change);
    }

    /// Records a change whose image payloads were retained before objects were removed.
    pub(crate) fn commit_held(&mut self, kind: CommittedEdit, deltas: Vec<ObjectDelta>) {
        if kind != CommittedEdit::Text {
            self.text_burst = None;
        }
        self.discard_redo();
        let change = self.change(kind, deltas);
        self.history.push_undo(change);
    }

    fn change(&mut self, kind: CommittedEdit, deltas: Vec<ObjectDelta>) -> Change {
        let epoch_before = self.epoch;
        self.next_epoch += 1;
        self.epoch = self.next_epoch;
        Change {
            kind,
            deltas,
            epoch_before,
            epoch_after: self.epoch,
        }
    }

    /// Reverts the newest commit. Returns false when the stack is empty or a
    /// modal gesture is active.
    pub fn undo(&mut self) -> bool {
        if self.modal.is_some() {
            return false;
        }
        self.text_burst = None;
        let Some(change) = self.history.pop_undo() else {
            return false;
        };
        self.epoch = change.epoch_before;
        apply(self, &change, true);
        self.history.push_redo(change);
        self.sync_selection();
        true
    }

    /// Replays the newest undone commit.
    pub fn redo(&mut self) -> bool {
        if self.modal.is_some() {
            return false;
        }
        self.text_burst = None;
        let Some(change) = self.history.pop_redo() else {
            return false;
        };
        self.epoch = change.epoch_after;
        apply(self, &change, false);
        self.history.push_undo(change);
        self.sync_selection();
        true
    }

    fn discard_redo(&mut self) {
        let redo = self.history.take_redo();
        for change in redo {
            release_change(&mut self.document, &change);
        }
    }
}

fn retain_change(document: &mut Document, change: &Change) {
    for delta in &change.deltas {
        if let Some(payload) = delta.retained_payload() {
            document.retain_payload(payload);
        }
    }
}

fn release_change(document: &mut Document, change: &Change) {
    for delta in &change.deltas {
        if let Some(payload) = delta.retained_payload() {
            document.release_payload(payload);
        }
    }
}

fn apply(session: &mut Session, change: &Change, undo: bool) {
    if undo {
        for delta in &change.deltas {
            if let ObjectDelta::Remove { id, state } = delta {
                session.document.restore_object(*id, state);
            }
        }
        apply_fields(session, &change.deltas, true);
        for delta in &change.deltas {
            if let ObjectDelta::Add { id, .. } = delta {
                session.remove_object(*id);
            }
        }
    } else {
        for delta in &change.deltas {
            if let ObjectDelta::Remove { id, .. } = delta {
                session.remove_object(*id);
            }
        }
        apply_fields(session, &change.deltas, false);
        for delta in &change.deltas {
            if let ObjectDelta::Add { id, state } = delta {
                session.document.restore_object(*id, state);
            }
        }
    }
}

fn apply_fields(session: &mut Session, deltas: &[ObjectDelta], undo: bool) {
    for delta in deltas {
        match delta {
            ObjectDelta::Transform { id, before, after } => {
                let transform = if undo { *before } else { *after };
                session.document.set_transform(*id, transform);
            }
            ObjectDelta::Parent { id, before, after } => {
                let parent = if undo { *before } else { *after };
                let _ = session.document.set_parent(*id, parent);
            }
            ObjectDelta::ZIndex { id, before, after } => {
                let z_index = if undo { *before } else { *after };
                session.document.set_z_index(*id, z_index);
            }
            ObjectDelta::Connect { id, connection } => {
                if undo {
                    session.document.disconnect(*id);
                } else {
                    session.document.restore_connection(*id, *connection);
                }
            }
            ObjectDelta::Disconnect { id, connection } => {
                if undo {
                    session.document.restore_connection(*id, *connection);
                } else {
                    session.document.disconnect(*id);
                }
            }
            ObjectDelta::Payload { id, before, after } => {
                let payload = if undo { before.clone() } else { after.clone() };
                session.document.replace_payload(*id, payload);
            }
            ObjectDelta::Add { .. } | ObjectDelta::Remove { .. } => {}
        }
    }
}

impl History {
    /// Rewrites the newest text commit when it already belongs to `id`.
    pub(crate) fn amend_text(&mut self, id: ObjectId, after: Payload) -> bool {
        let Some(change) = self.undo.last_mut() else {
            return false;
        };
        if change.kind != CommittedEdit::Text {
            return false;
        }
        let [
            ObjectDelta::Payload {
                id: delta_id,
                after: slot,
                ..
            },
        ] = change.deltas.as_mut_slice()
        else {
            return false;
        };
        if *delta_id != id {
            return false;
        }
        *slot = after;
        true
    }
}
