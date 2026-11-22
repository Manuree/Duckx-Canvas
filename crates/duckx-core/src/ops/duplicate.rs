//! `object.duplicate`.

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, DocumentError};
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
        let selected: HashSet<ObjectId> = session.selection().iter().collect();
        let sources: Vec<ObjectId> = session
            .document
            .stack_order()
            .into_iter()
            .filter(|id| selected.contains(id))
            .collect();
        let mut clones = Vec::with_capacity(sources.len());
        for source in sources {
            let Some(clone) = session.document.clone_object(source) else {
                for clone in clones {
                    session.document.remove_object(clone);
                }
                return OpResult::Rejected(OpReject::Document(DocumentError::MissingObject(
                    source,
                )));
            };
            if let Some(mut transform) = session.document.object(clone).map(|o| o.transform()) {
                transform.translation.x += OFFSET.x;
                transform.translation.y += OFFSET.y;
                session.document.set_transform(clone, transform);
            }
            clones.push(clone);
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
