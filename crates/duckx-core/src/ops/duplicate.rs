//! `object.duplicate`.

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, DocumentError, expand_frame_members, frames_fully_containing};
use crate::math::Vec2;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

const OFFSET: Vec2 = Vec2::new(24.0, 24.0);

/// Clones every live selected object, offset by 24 units, and selects the copies.
#[derive(Clone, Copy, Debug, Default)]
pub struct DuplicateObjects;

impl OneShot for DuplicateObjects {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, context: &Context) -> bool {
        context
            .selection()
            .iter()
            .any(|id| document.object(id).is_some())
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let selected: Vec<ObjectId> = session.selection().iter().collect();
        let expanded = expand_frame_members(&session.document, &selected);
        let expanded_set: HashSet<ObjectId> = expanded.iter().copied().collect();
        let sources: Vec<ObjectId> = session
            .document
            .stack_order()
            .into_iter()
            .filter(|id| expanded_set.contains(id))
            .collect();
        let mut clones = Vec::with_capacity(sources.len());
        let mut source_to_clone = std::collections::HashMap::with_capacity(sources.len());
        for source in sources {
            let Some(clone) = session.document.clone_object(source) else {
                for clone in clones {
                    session.document.remove_object(clone);
                }
                return OpResult::Rejected(OpReject::Document(DocumentError::MissingObject(
                    source,
                )));
            };
            source_to_clone.insert(source, clone);
            clones.push(clone);
        }
        for (&source, &clone) in &source_to_clone {
            let parent = session
                .document
                .object(source)
                .and_then(|object| object.parent());
            if let Some(parent) = parent
                && let Some(&mapped) = source_to_clone.get(&parent)
            {
                let _ = session.document.set_parent(clone, Some(mapped));
            }
            if let Some(mut transform) = session.document.object(clone).map(|o| o.transform()) {
                transform.translation.x += OFFSET.x;
                transform.translation.y += OFFSET.y;
                session.document.set_transform(clone, transform);
            }
            let parent = session
                .document
                .object(clone)
                .and_then(|object| object.parent());
            if let Some(parent) = parent
                && !frames_fully_containing(&session.document, clone).contains(&parent)
            {
                let _ = session.document.set_parent(clone, None);
            }
        }
        let deltas = clones
            .iter()
            .filter_map(|id| {
                let state = session.document.snapshot(*id)?;
                Some(ObjectDelta::Add { id: *id, state })
            })
            .collect();
        session.select_set(clones.iter().copied());
        session.commit(CommittedEdit::ObjectDuplicate, deltas);
        OpResult::Done(clones)
    }
}
