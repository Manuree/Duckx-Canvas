//! `object.delete` (ROADMAP 2.4).

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload};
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
        delete_ids(session, ids)
    }
}

/// Deletes the specified live objects as one commit without requiring or disturbing selection.
#[derive(Clone, Debug, Default)]
pub struct DeleteObjectIds {
    pub ids: Vec<ObjectId>,
}

impl OneShot for DeleteObjectIds {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.ids.iter().any(|id| document.object(*id).is_some())
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let mut seen = HashSet::with_capacity(self.ids.len());
        let ids: Vec<ObjectId> = self
            .ids
            .into_iter()
            .filter(|id| seen.insert(*id) && session.document.object(*id).is_some())
            .collect();
        delete_ids(session, ids)
    }
}

fn delete_ids(session: &mut Session, mut ids: Vec<ObjectId>) -> OpResult<usize> {
    let mut cursor = 0;
    while cursor < ids.len() {
        let id = ids[cursor];
        if crate::data::is_node_group(&session.document, id) {
            for child in session.document.children(id) {
                if !ids.contains(&child) {
                    ids.push(child);
                }
            }
        }
        cursor += 1;
    }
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
    let flows = FlowDetach::capture(&session.document, &selected);
    for id in &ids {
        session.remove_object(*id);
    }
    flows.finish(&session.document, &mut deltas);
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

/// Flows that survive a removal but lose a target. Removing the target turns
/// that end into a canvas point, and these deltas let undo reattach it.
pub(crate) struct FlowDetach(Vec<(ObjectId, Payload)>);

impl FlowDetach {
    /// Call before removing `removed`.
    pub(crate) fn capture(document: &Document, removed: &HashSet<ObjectId>) -> Self {
        Self(
            document
                .flow_ids()
                .into_iter()
                .filter(|id| !removed.contains(id))
                .filter_map(|id| {
                    let payload = document.object_payload_ref(id)?;
                    let Payload::Flow(flow) = payload else {
                        return None;
                    };
                    flow.targets()
                        .any(|target| removed.contains(&target))
                        .then(|| (id, payload.clone()))
                })
                .collect(),
        )
    }

    /// Call after removing, then commit `deltas`.
    pub(crate) fn finish(self, document: &Document, deltas: &mut Vec<ObjectDelta>) {
        for (id, before) in self.0 {
            let Some(after) = document.object_payload(id) else {
                continue;
            };
            if after != before {
                deltas.push(ObjectDelta::Payload { id, before, after });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn delete_object_ids_removes_targets_without_clearing_other_selection() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(keep) = session.exec(AddObject {
            name: "keep".to_string(),
            object: NewObject::Text(crate::Text::new("keep")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add keep");
        };
        let OpResult::Done(drop_a) = session.exec(AddObject {
            name: "drop-a".to_string(),
            object: NewObject::Text(crate::Text::new("a")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add drop_a");
        };
        let OpResult::Done(drop_b) = session.exec(AddObject {
            name: "drop-b".to_string(),
            object: NewObject::Text(crate::Text::new("b")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add drop_b");
        };

        session.select_set(vec![keep]);
        let OpResult::Done(count) = session.exec(DeleteObjectIds {
            ids: vec![drop_a, drop_b, drop_a],
        }) else {
            panic!("delete ids");
        };
        assert_eq!(count, 2);
        assert!(session.document().object(keep).is_some());
        assert!(session.document().object(drop_a).is_none());
        assert!(session.document().object(drop_b).is_none());
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![keep]);

        assert!(session.undo());
        assert!(session.document().object(drop_a).is_some());
        assert!(session.document().object(drop_b).is_some());

        assert!(session.redo());
        assert!(session.document().object(drop_a).is_none());
        assert!(session.document().object(drop_b).is_none());
    }
}
