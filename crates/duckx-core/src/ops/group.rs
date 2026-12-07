//! Group / ungroup and Clip Group (Make / Release Clipping Mask) in one undo step.

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{
    Document, Group, Payload, can_clip_members, group_members, is_clip_group, is_frame, is_group,
    union_tight_aabb,
};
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

        let Ok(group_id) =
            session
                .document
                .add_group("Group", Group::new(width, height), transform, parent)
        else {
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
            let mut deltas = vec![ObjectDelta::Remove { id: self.id, state }];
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
        deltas.push(ObjectDelta::Remove { id: self.id, state });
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

fn set_group_clip(session: &mut Session, group_id: ObjectId, clip: bool) -> OpResult<ObjectId> {
    let Some(Payload::Group(mut group)) = session.document.object_payload(group_id) else {
        return OpResult::Rejected(OpReject::PollFailed);
    };
    if group.clip == clip {
        return OpResult::Done(group_id);
    }
    let before = Payload::Group(group.clone());
    group.clip = clip;
    let after = Payload::Group(group);
    session.document.retain_payload(&before);
    if !session.document.replace_payload(group_id, after.clone()) {
        session.document.release_payload(&before);
        session.document.release_payload(&after);
        return OpResult::Rejected(OpReject::PollFailed);
    }
    session.document.retain_payload(&after);
    session.document.release_payload(&after);
    session.select_only(group_id);
    session.commit_held(
        CommittedEdit::Group,
        vec![ObjectDelta::Payload {
            id: group_id,
            before,
            after,
        }],
    );
    OpResult::Done(group_id)
}

/// Turns the selection into a Clip Group: front-most Path child masks the rest.
///
/// Accepts either one existing group (with a Path + content) or 2+ objects that
/// will be grouped first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MakeClippingMask {
    pub ids: Vec<ObjectId>,
}

impl OneShot for MakeClippingMask {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        if self.ids.len() == 1 && is_group(document, self.ids[0]) {
            let members = group_members(document, self.ids[0]);
            return !is_clip_group(document, self.ids[0]) && can_clip_members(document, &members);
        }
        groupable_ids(document, &self.ids)
            .is_some_and(|ordered| can_clip_members(document, &ordered))
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        if self.ids.len() == 1 && is_group(&session.document, self.ids[0]) {
            let id = self.ids[0];
            let members = group_members(&session.document, id);
            if is_clip_group(&session.document, id)
                || !can_clip_members(&session.document, &members)
            {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            return set_group_clip(session, id, true);
        }

        let Some(ordered) = groupable_ids(&session.document, &self.ids) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if !can_clip_members(&session.document, &ordered) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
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
        let mut clip_group = Group::new(width, height);
        clip_group.clip = true;
        let Ok(group_id) = session
            .document
            .add_group("Group", clip_group, transform, parent)
        else {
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

/// Clears [`Group::clip`] on a Clip Group (members stay grouped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseClippingMask {
    pub id: ObjectId,
}

impl OneShot for ReleaseClippingMask {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        is_clip_group(document, self.id)
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        if !is_clip_group(&session.document, self.id) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        set_group_clip(session, self.id, false)
    }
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
        let OpResult::Done(group) = session.exec(GroupObjects { ids: vec![a, b] }) else {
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
        let OpResult::Done(group) = session.exec(GroupObjects { ids: vec![a, b] }) else {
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
        let OpResult::Done(group) = session.exec(GroupObjects { ids: vec![a, b] }) else {
            panic!("group");
        };
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(group)
        );
    }

    #[test]
    fn make_and_release_clipping_mask_round_trip() {
        use crate::data::{clip_mask_id, is_clip_group};
        use crate::ops::{MakeClippingMask, NewObject, ReleaseClippingMask};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mask = add_rect(&mut session, "Mask", 0.0, 0.0);
        let OpResult::Done(photo) = session.exec(AddObject {
            name: "Photo".into(),
            object: NewObject::Image {
                width: 40.0,
                height: 40.0,
                bytes: b"px".to_vec(),
            },
            transform: place(10.0, 10.0),
            parent: None,
        }) else {
            panic!("add image");
        };
        let OpResult::Done(group) = session.exec(MakeClippingMask {
            ids: vec![mask, photo],
        }) else {
            panic!("make clip");
        };
        assert!(is_clip_group(session.document(), group));
        assert_eq!(clip_mask_id(session.document(), group), Some(mask));
        assert!(session.undo());
        assert!(session.document().object(group).is_none());
        assert_eq!(session.document().object(mask).unwrap().parent(), None);
        assert!(session.redo());
        assert!(is_clip_group(session.document(), group));

        let OpResult::Done(_) = session.exec(ReleaseClippingMask { id: group }) else {
            panic!("release");
        };
        assert!(!is_clip_group(session.document(), group));
        assert!(session.document().object(mask).is_some());
        assert!(session.document().object(photo).is_some());
    }

    #[test]
    fn promote_to_outer_groups_selects_a_clip_once() {
        use crate::data::promote_to_outer_groups;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mask = add_rect(&mut session, "Mask", 0.0, 0.0);
        let photo = add_rect(&mut session, "Photo", 10.0, 10.0);
        let loose = add_rect(&mut session, "Loose", 200.0, 0.0);
        let OpResult::Done(group) = session.exec(MakeClippingMask {
            ids: vec![mask, photo],
        }) else {
            panic!("make clip");
        };
        let promoted = promote_to_outer_groups(session.document(), [mask, photo, group, loose]);
        assert_eq!(promoted, vec![group, loose]);
    }
}
