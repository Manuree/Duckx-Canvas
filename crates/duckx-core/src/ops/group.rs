//! Group and ungroup selected objects in one undo step.

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Group, is_frame, is_group, union_tight_aabb};
use crate::math::{Transform2D, Vec2};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Creates a [`Payload::Group`] and reparents the selected objects into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupObjects {
    pub ids: Vec<ObjectId>,
}

impl OneShot for GroupObjects {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        groupable_ids(document, &self.ids).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        let Some(ordered) = groupable_ids(&session.document, &self.ids) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(bounds) = union_tight_aabb(&session.document, &ordered) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let width = (bounds.max.x - bounds.min.x).max(Group::MIN_EXTENT);
        let height = (bounds.max.y - bounds.min.y).max(Group::MIN_EXTENT);
        let parent = common_parent(&session.document, &ordered);
        let transform = Transform2D {
            translation: Vec2::new(bounds.min.x, bounds.min.y),
            ..Transform2D::IDENTITY
        };

        let Ok(group_id) = session.document.add_group(
            "Group",
            Group::new(width, height),
            transform,
            parent,
        ) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(group_state) = session.document.snapshot(group_id) else {
            let _ = session.remove_object(group_id);
            return OpResult::Rejected(OpReject::PollFailed);
        };

        let mut deltas = vec![ObjectDelta::Add {
            id: group_id,
            state: group_state,
        }];
        for &id in &ordered {
            let Some(before) = session.document.object(id).map(|o| o.parent()) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            if before == Some(group_id) {
                continue;
            }
            if session.document.set_parent(id, Some(group_id)).is_err() {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            deltas.push(ObjectDelta::Parent {
                id,
                before,
                after: Some(group_id),
            });
        }

        session.select_only(group_id);
        session.commit_held(CommittedEdit::Group, deltas);
        OpResult::Done(group_id)
    }
}

/// Removes a group and reparents its children to the group's former parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UngroupObjects {
    pub id: ObjectId,
}

impl OneShot for UngroupObjects {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        is_group(document, self.id)
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        if !is_group(&session.document, self.id) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let Some(group_obj) = session.document.object(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let parent = group_obj.parent();
        let children: Vec<ObjectId> = session.document.children(self.id);
        if children.is_empty() {
            // Empty group: just delete it.
            let Some(state) = session.document.snapshot(self.id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            let mut deltas = vec![ObjectDelta::Remove {
                id: self.id,
                state,
            }];
            for (conn_id, connection) in session
                .document
                .connections_touching(&HashSet::from([self.id]))
            {
                deltas.push(ObjectDelta::Disconnect {
                    id: conn_id,
                    connection,
                });
            }
            session.remove_object(self.id);
            session.clear_selection();
            session.commit_held(CommittedEdit::Ungroup, deltas);
            return OpResult::Done(Vec::new());
        }

        let mut deltas = Vec::new();
        for &child in &children {
            let Some(before) = session.document.object(child).map(|o| o.parent()) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            if session.document.set_parent(child, parent).is_err() {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            deltas.push(ObjectDelta::Parent {
                id: child,
                before,
                after: parent,
            });
        }

        let Some(state) = session.document.snapshot(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        for (conn_id, connection) in session
            .document
            .connections_touching(&HashSet::from([self.id]))
        {
            deltas.push(ObjectDelta::Disconnect {
                id: conn_id,
                connection,
            });
        }
        deltas.push(ObjectDelta::Remove {
            id: self.id,
            state,
        });
        session.remove_object(self.id);
        session.select_set(children.iter().copied());
        session.commit_held(CommittedEdit::Ungroup, deltas);
        OpResult::Done(children)
    }
}

fn groupable_ids(document: &Document, ids: &[ObjectId]) -> Option<Vec<ObjectId>> {
    let mut wanted = HashSet::new();
    for &id in ids {
        if document.object(id).is_none() || is_frame(document, id) {
            return None;
        }
        // Skip ids that are already nested under another selected group.
        if let Some(outer) = crate::data::outermost_group(document, id)
            && ids.contains(&outer)
            && outer != id
        {
            continue;
        }
        wanted.insert(id);
    }
    if wanted.len() < 2 {
        return None;
    }
    let ordered: Vec<ObjectId> = document
        .stack_order()
        .into_iter()
        .filter(|id| wanted.contains(id))
        .collect();
    (ordered.len() == wanted.len()).then_some(ordered)
}

fn common_parent(document: &Document, ids: &[ObjectId]) -> Option<ObjectId> {
    let mut iter = ids.iter().filter_map(|id| document.object(*id)?.parent());
    let first = iter.next()?;
    iter.all(|p| p == first).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::VectorPath;
    use crate::ops::{AddObject, NewObject, PathfinderApply, PathfinderOp};
    use crate::session::Session;

    fn place(x: f32, y: f32) -> Transform2D {
        Transform2D {
            translation: Vec2::new(x, y),
            ..Transform2D::IDENTITY
        }
    }

    fn add_rect(session: &mut Session, name: &str, x: f32, y: f32) -> ObjectId {
        let OpResult::Done(id) = session.exec(AddObject {
            name: name.into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: place(x, y),
            parent: None,
        }) else {
            panic!("add {name}");
        };
        id
    }

    #[test]
    fn group_and_ungroup_round_trip_with_undo() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = add_rect(&mut session, "A", 0.0, 0.0);
        let b = add_rect(&mut session, "B", 60.0, 0.0);
        let OpResult::Done(group) = session.exec(GroupObjects {
            ids: vec![a, b],
        }) else {
            panic!("group");
        };
        assert!(is_group(session.document(), group));
        assert_eq!(session.document().object(a).unwrap().parent(), Some(group));
        assert_eq!(session.document().object(b).unwrap().parent(), Some(group));
        assert_eq!(session.selection().active(), Some(group));

        let OpResult::Done(children) = session.exec(UngroupObjects { id: group }) else {
            panic!("ungroup");
        };
        assert_eq!(children.len(), 2);
        assert!(session.document().object(group).is_none());
        assert_eq!(session.document().object(a).unwrap().parent(), None);

        assert!(session.undo());
        assert!(is_group(session.document(), group));
        assert_eq!(session.document().object(a).unwrap().parent(), Some(group));
        assert!(session.redo());
        assert!(session.document().object(group).is_none());
    }

    #[test]
    fn pathfinder_expands_grouped_paths() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = add_rect(&mut session, "A", 0.0, 0.0);
        let b = add_rect(&mut session, "B", 20.0, 20.0);
        let OpResult::Done(group) = session.exec(GroupObjects {
            ids: vec![a, b],
        }) else {
            panic!("group");
        };
        let OpResult::Done(created) = session.exec(PathfinderApply {
            op: PathfinderOp::Unite,
            ids: vec![group],
        }) else {
            panic!("pathfinder on group");
        };
        assert_eq!(created.len(), 1);
        assert!(session.document().object(group).is_none());
        assert!(session.document().object(a).is_none());
        assert!(session.document().object(b).is_none());
    }

    #[test]
    fn hit_test_promotes_child_to_group() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = add_rect(&mut session, "A", 0.0, 0.0);
        let b = add_rect(&mut session, "B", 60.0, 0.0);
        let OpResult::Done(group) = session.exec(GroupObjects {
            ids: vec![a, b],
        }) else {
            panic!("group");
        };
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(group)
        );
    }
}
