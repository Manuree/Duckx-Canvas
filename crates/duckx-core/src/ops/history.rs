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
    ObjectPaste,
    BentoArrange,
    ZOrder,
    TransformTranslate,
    TransformScale,
    TransformRotate,
    Connect,
    Disconnect,
    /// Text content or style. Consecutive edits of one object can amend this step.
    Text,
    /// Code block source, metadata, or style.
    CodeBlock,
    /// Markdown content, preview toggle, or style.
    Markdown,
    /// Bookmark label or style.
    Bookmark,
    /// Todo list title, tasks, or metrics.
    TodoList,
    /// Scheduled tasks title, rows, bars, granularity, or metrics.
    ScheduledTasks,
    /// Copy Files widget configuration, paths, selection, or metrics.
    CopyFiles,
    /// Ascii artboard grid cells, title, theme, grid visibility, or metrics.
    AsciiArtboard,
    /// Comic grid cut tree, panel images, or style metrics.
    ComicGrid,
    /// Image pixels replaced in place. Layout size stays the same.
    Image,
    /// Anchor or handle edit on a path. One drag is one step.
    Path,
    /// Freehand ink stroke or style edit on a draw layer.
    Draw,
    /// Endpoint or style edit on a line/arrow object.
    Line,
    /// Processing or output node parameters.
    Node,
    /// Batch style change (paste style or apply preset).
    Style,
    /// Explicit frame membership.
    Parent,
    /// Object name change.
    Rename,
    /// Frame sync merge (Append / Update From / Update To).
    FrameSync,
    /// Embedded hyperlink URL change on a Text, Image, SVG, or Path object.
    ObjectUrl,
    /// Convert an SVG object into one or more editable vector path objects.
    SvgToPaths,
    /// Convert one or more Text objects into editable glyph-outline path objects.
    TextToPaths,
    /// Boolean pathfinder on two or more paths. One undo step replaces the inputs.
    Pathfinder,
    /// Create a multi-object group.
    Group,
    /// Dissolve a group and reparent its children.
    Ungroup,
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
    Name {
        id: ObjectId,
        before: String,
        after: String,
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
            | ObjectDelta::Name { id, .. }
            | ObjectDelta::Transform { id, .. }
            | ObjectDelta::Parent { id, .. }
            | ObjectDelta::ZIndex { id, .. } => *id,
            ObjectDelta::Connect { connection, .. }
            | ObjectDelta::Disconnect { connection, .. } => connection.to_object,
            ObjectDelta::Payload { id, .. } => *id,
        }
    }

    pub(crate) fn for_each_retained_payload(&self, mut f: impl FnMut(&Payload)) {
        match self {
            ObjectDelta::Add { state, .. } | ObjectDelta::Remove { state, .. } => {
                f(&state.payload);
            }
            ObjectDelta::Payload { before, after, .. } => {
                f(before);
                f(after);
            }
            ObjectDelta::Name { .. }
            | ObjectDelta::Transform { .. }
            | ObjectDelta::Parent { .. }
            | ObjectDelta::ZIndex { .. }
            | ObjectDelta::Connect { .. }
            | ObjectDelta::Disconnect { .. } => {}
        }
    }

    pub(crate) fn retained_payload(&self) -> Option<&Payload> {
        match self {
            ObjectDelta::Add { state, .. } | ObjectDelta::Remove { state, .. } => {
                Some(&state.payload)
            }
            ObjectDelta::Name { .. }
            | ObjectDelta::Transform { .. }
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
        if kind != CommittedEdit::CodeBlock {
            self.code_burst = None;
        }
        if kind != CommittedEdit::Markdown {
            self.markdown_burst = None;
        }
        if kind != CommittedEdit::Bookmark {
            self.bookmark_burst = None;
        }
        if kind != CommittedEdit::TodoList {
            self.todo_burst = None;
        }
        if kind != CommittedEdit::ScheduledTasks {
            self.scheduled_tasks_burst = None;
            self.copy_files_burst = None;
        }
        if kind != CommittedEdit::CopyFiles {
            self.copy_files_burst = None;
        }
        if kind != CommittedEdit::AsciiArtboard {
            self.ascii_burst = None;
        }
        if kind != CommittedEdit::ComicGrid {
            self.comic_grid_burst = None;
        }
        if kind != CommittedEdit::Path {
            self.path_burst = None;
        }
        if kind != CommittedEdit::Draw {
            self.draw_burst = None;
        }
        if kind != CommittedEdit::Line {
            self.line_burst = None;
        }
        if kind != CommittedEdit::Node {
            self.node_burst = None;
        }
        if kind != CommittedEdit::BentoArrange {
            self.bento_burst = None;
        }
        if kind != CommittedEdit::Style {
            self.style_burst = None;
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
        if kind != CommittedEdit::CodeBlock {
            self.code_burst = None;
        }
        if kind != CommittedEdit::Markdown {
            self.markdown_burst = None;
        }
        if kind != CommittedEdit::Bookmark {
            self.bookmark_burst = None;
        }
        if kind != CommittedEdit::TodoList {
            self.todo_burst = None;
        }
        if kind != CommittedEdit::ScheduledTasks {
            self.scheduled_tasks_burst = None;
            self.copy_files_burst = None;
        }
        if kind != CommittedEdit::CopyFiles {
            self.copy_files_burst = None;
        }
        if kind != CommittedEdit::AsciiArtboard {
            self.ascii_burst = None;
        }
        if kind != CommittedEdit::ComicGrid {
            self.comic_grid_burst = None;
        }
        if kind != CommittedEdit::Path {
            self.path_burst = None;
        }
        if kind != CommittedEdit::Draw {
            self.draw_burst = None;
        }
        if kind != CommittedEdit::Line {
            self.line_burst = None;
        }
        if kind != CommittedEdit::Node {
            self.node_burst = None;
        }
        if kind != CommittedEdit::BentoArrange {
            self.bento_burst = None;
        }
        if kind != CommittedEdit::Style {
            self.style_burst = None;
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
        self.code_burst = None;
        self.markdown_burst = None;
        self.bookmark_burst = None;
        self.todo_burst = None;
        self.scheduled_tasks_burst = None;
        self.copy_files_burst = None;
        self.ascii_burst = None;
        self.comic_grid_burst = None;
        self.path_burst = None;
        self.draw_burst = None;
        self.line_burst = None;
        self.node_burst = None;
        self.bento_burst = None;
        self.style_burst = None;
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
        self.code_burst = None;
        self.markdown_burst = None;
        self.bookmark_burst = None;
        self.todo_burst = None;
        self.scheduled_tasks_burst = None;
        self.copy_files_burst = None;
        self.ascii_burst = None;
        self.comic_grid_burst = None;
        self.path_burst = None;
        self.draw_burst = None;
        self.line_burst = None;
        self.node_burst = None;
        self.bento_burst = None;
        self.style_burst = None;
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
        delta.for_each_retained_payload(|payload| {
            document.retain_payload(payload);
        });
    }
}

fn release_change(document: &mut Document, change: &Change) {
    for delta in &change.deltas {
        delta.for_each_retained_payload(|payload| {
            document.release_payload(payload);
        });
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
    let iter: Box<dyn Iterator<Item = &ObjectDelta>> = if undo {
        Box::new(deltas.iter().rev())
    } else {
        Box::new(deltas.iter())
    };
    for delta in iter {
        match delta {
            ObjectDelta::Name { id, before, after } => {
                let name = if undo { before.clone() } else { after.clone() };
                session.document.set_name(*id, name);
            }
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

    /// Rewrites the newest code block step for `id`.
    pub(crate) fn amend_code_block(&mut self, id: ObjectId, after: Payload) -> bool {
        self.amend_payload_step(CommittedEdit::CodeBlock, id, after, None)
    }

    /// Rewrites the newest markdown step for `id`.
    pub(crate) fn amend_markdown(&mut self, id: ObjectId, after: Payload) -> bool {
        self.amend_payload_step(CommittedEdit::Markdown, id, after, None)
    }

    /// Rewrites the newest bookmark step for `id`.
    pub(crate) fn amend_bookmark(&mut self, id: ObjectId, after: Payload) -> bool {
        self.amend_payload_step(CommittedEdit::Bookmark, id, after, None)
    }

    /// Rewrites the newest todo list step for `id`.
    pub(crate) fn amend_todo_list(&mut self, id: ObjectId, after: Payload) -> bool {
        self.amend_payload_step(CommittedEdit::TodoList, id, after, None)
    }

    /// Rewrites the newest scheduled tasks step for `id`.
    pub(crate) fn amend_scheduled_tasks(&mut self, id: ObjectId, after: Payload) -> bool {
        self.amend_payload_step(CommittedEdit::ScheduledTasks, id, after, None)
    }

    /// Rewrites the newest copy files step for `id`.
    pub(crate) fn amend_copy_files(&mut self, id: ObjectId, after: Payload) -> bool {
        self.amend_payload_step(CommittedEdit::CopyFiles, id, after, None)
    }

    /// Rewrites the newest ascii artboard step for `id`.
    pub(crate) fn amend_ascii_artboard(&mut self, id: ObjectId, after: Payload) -> bool {
        self.amend_payload_step(CommittedEdit::AsciiArtboard, id, after, None)
    }

    /// Rewrites the newest comic grid step for `id`, returning the previous `after` payload.
    pub(crate) fn amend_comic_grid(&mut self, id: ObjectId, after: Payload) -> Option<Payload> {
        let change = self.undo.last_mut()?;
        if change.kind != CommittedEdit::ComicGrid {
            return None;
        }
        let [
            ObjectDelta::Payload {
                id: delta_id,
                after: slot,
                ..
            },
        ] = change.deltas.as_mut_slice()
        else {
            return None;
        };
        if *delta_id != id {
            return None;
        }
        Some(std::mem::replace(slot, after))
    }

    /// Rewrites the newest path step for `id`, updating or appending a transform delta when needed.
    pub(crate) fn amend_path(
        &mut self,
        id: ObjectId,
        after: Payload,
        before_transform: Transform2D,
        after_transform: Transform2D,
    ) -> bool {
        self.amend_payload_step(
            CommittedEdit::Path,
            id,
            after,
            Some((Some(before_transform), after_transform)),
        )
    }

    /// Rewrites the newest draw step for `id`.
    pub(crate) fn amend_draw(
        &mut self,
        id: ObjectId,
        after: Payload,
        transform: Option<Transform2D>,
    ) -> bool {
        self.amend_payload_step(
            CommittedEdit::Draw,
            id,
            after,
            transform.map(|next| (None, next)),
        )
    }

    /// Rewrites the newest line step for `id`.
    pub(crate) fn amend_line(
        &mut self,
        id: ObjectId,
        after: Payload,
        transform: Option<Transform2D>,
    ) -> bool {
        self.amend_payload_step(
            CommittedEdit::Line,
            id,
            after,
            transform.map(|next| (None, next)),
        )
    }

    /// Rewrites the newest node step for `id`.
    pub(crate) fn amend_node(&mut self, id: ObjectId, after: Payload) -> bool {
        self.amend_payload_step(CommittedEdit::Node, id, after, None)
    }

    /// Rewrites the newest [`CommittedEdit::BentoArrange`] step, updating or appending transform deltas.
    pub(crate) fn amend_bento_arrange(
        &mut self,
        applied: &[(ObjectId, Transform2D, Transform2D)],
        epoch_after: u64,
    ) -> bool {
        let Some(change) = self.undo.last_mut() else {
            return false;
        };
        if change.kind != CommittedEdit::BentoArrange {
            return false;
        }
        for &(id, before, after) in applied {
            if let Some(ObjectDelta::Transform { after: slot, .. }) = change.deltas.iter_mut().find(
                |d| matches!(d, ObjectDelta::Transform { id: delta_id, .. } if *delta_id == id),
            ) {
                *slot = after;
            } else {
                change
                    .deltas
                    .push(ObjectDelta::Transform { id, before, after });
            }
        }
        change.epoch_after = epoch_after;
        true
    }

    /// Rewrites the newest [`CommittedEdit::Style`] step.
    ///
    /// Returns the payload values previously stored in that step so the caller
    /// can release their assets. Fails before writing when an update has no
    /// matching delta.
    pub(crate) fn amend_style(
        &mut self,
        updates: &[(ObjectId, Payload)],
        transforms: &[(ObjectId, Transform2D)],
    ) -> Option<Vec<Payload>> {
        let change = self.undo.last_mut()?;
        if change.kind != CommittedEdit::Style {
            return None;
        }
        let payloads_ok = updates.iter().all(|(id, _)| {
            change.deltas.iter().any(|delta| {
                matches!(delta, ObjectDelta::Payload { id: delta_id, .. } if delta_id == id)
            })
        });
        let transforms_ok = transforms.iter().all(|(id, _)| {
            change.deltas.iter().any(|delta| {
                matches!(delta, ObjectDelta::Transform { id: delta_id, .. } if delta_id == id)
            })
        });
        if !payloads_ok || !transforms_ok {
            return None;
        }
        let mut previous = Vec::with_capacity(updates.len());
        for (id, _) in updates {
            let after = change.deltas.iter().find_map(|delta| match delta {
                ObjectDelta::Payload {
                    id: delta_id,
                    after,
                    ..
                } if delta_id == id => Some(after.clone()),
                _ => None,
            })?;
            previous.push(after);
        }
        for (id, after) in updates {
            for delta in &mut change.deltas {
                if let ObjectDelta::Payload {
                    id: delta_id,
                    after: slot,
                    ..
                } = delta
                    && delta_id == id
                {
                    *slot = after.clone();
                }
            }
        }
        for (id, after_transform) in transforms {
            for delta in &mut change.deltas {
                if let ObjectDelta::Transform {
                    id: delta_id,
                    after: slot,
                    ..
                } = delta
                    && delta_id == id
                {
                    *slot = *after_transform;
                }
            }
        }
        Some(previous)
    }

    fn amend_payload_step(
        &mut self,
        kind: CommittedEdit,
        id: ObjectId,
        after: Payload,
        transform: Option<(Option<Transform2D>, Transform2D)>,
    ) -> bool {
        let Some(change) = self.undo.last_mut() else {
            return false;
        };
        if change.kind != kind {
            return false;
        }
        let mut payload_ok = false;
        let mut transform_found = false;
        for delta in &mut change.deltas {
            match delta {
                ObjectDelta::Payload {
                    id: delta_id,
                    after: slot,
                    ..
                } if *delta_id == id => {
                    *slot = after.clone();
                    payload_ok = true;
                }
                ObjectDelta::Transform {
                    id: delta_id,
                    after: slot,
                    ..
                } if *delta_id == id => {
                    if let Some((_, next)) = transform {
                        *slot = next;
                        transform_found = true;
                    }
                }
                _ => {}
            }
        }
        if !payload_ok {
            return false;
        }
        match transform {
            None => true,
            Some((None, _)) => transform_found,
            Some((Some(before), after_transform)) => {
                if !transform_found && after_transform != before {
                    change.deltas.push(ObjectDelta::Transform {
                        id,
                        before,
                        after: after_transform,
                    });
                }
                true
            }
        }
    }
}
