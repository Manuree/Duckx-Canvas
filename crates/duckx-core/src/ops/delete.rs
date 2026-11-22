//! `object.delete` (ROADMAP 2.4).

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::Document;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpResult};
use crate::session::Session;

/// Deletes every live selected object as one commit.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeleteObjects;

impl OneShot for DeleteObjects {
    type Output = usize;

    fn poll(&self, document: &Document, context: &Context) -> bool {
        context
            .selection()
            .iter()
            .any(|id| document.object(id).is_some())
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let ids: Vec<ObjectId> = session
            .selection()
            .iter()
            .filter(|id| session.document.object(*id).is_some())
            .collect();
        let selected: HashSet<ObjectId> = ids.iter().copied().collect();
        let mut deltas = Vec::new();
        let mut parent_before = Vec::new();
        for id in &ids {
            let Some(state) = session.document.snapshot(*id) else {
                continue;
            };
            for child in session.document.children(*id) {
                if !selected.contains(&child) {
                    let parent = session
                        .document
                        .object(child)
                        .and_then(|object| object.parent());
                    parent_before.push((child, parent));
                }
            }
            deltas.push(ObjectDelta::Remove { id: *id, state });
        }
        for (id, connection) in session.document.connections_touching(&selected) {
            deltas.push(ObjectDelta::Disconnect { id, connection });
        }
        let count = deltas
            .iter()
            .filter(|delta| matches!(delta, ObjectDelta::Remove { .. }))
            .count();
        for delta in &deltas {
            if let Some(payload) = delta.retained_payload() {
                session.document.retain_payload(payload);
            }
        }
        for id in &ids {
            session.remove_object(*id);
        }
        for (child, before) in parent_before {
            let after = session
                .document
                .object(child)
                .and_then(|object| object.parent());
            if before != after {
                deltas.push(ObjectDelta::Parent {
                    id: child,
                    before,
                    after,
                });
            }
        }
        session.commit_held(CommittedEdit::ObjectDelete, deltas);
        OpResult::Done(count)
    }
}
