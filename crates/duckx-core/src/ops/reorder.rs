//! `object.z_order`: restack the selection.

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, expand_frame_members};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpResult};
use crate::session::Session;

/// Where [`ReorderSelection`] moves the selected block in the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackMove {
    Front,
    Forward,
    Backward,
    Back,
}

/// Moves the selection as one block in the z stack and compacts z to `0..len`.
///
/// Selected [`Payload::Group`](crate::data::Payload::Group) / Frame containers
/// expand to include their members so a Clip Group (mask + content) always
/// restacks as one unit — never leaving children stranded above/below the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReorderSelection {
    pub movement: StackMove,
}

/// Moves the specified objects as one block in the z stack without reading or disturbing selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReorderObjectIds {
    pub ids: Vec<ObjectId>,
    pub movement: StackMove,
}

fn restack_ids(document: &Document, ids: &[ObjectId], movement: StackMove) -> Option<Vec<ObjectId>> {
    let expanded: HashSet<ObjectId> = expand_frame_members(document, ids).into_iter().collect();
    restack(&document.stack_order(), &expanded, movement)
}

impl ReorderSelection {
    /// The new back-to-front order, or `None` when the stack would not change.
    fn restack(self, document: &Document, context: &Context) -> Option<Vec<ObjectId>> {
        let selected: Vec<ObjectId> = context.selection().iter().collect();
        restack_ids(document, &selected, self.movement)
    }
}

fn restack(
    order: &[ObjectId],
    selected: &HashSet<ObjectId>,
    movement: StackMove,
) -> Option<Vec<ObjectId>> {
    let (block, mut rest): (Vec<ObjectId>, Vec<ObjectId>) =
        order.iter().partition(|id| selected.contains(id));
    if block.is_empty() {
        return None;
    }
    let at = match movement {
        StackMove::Front => rest.len(),
        StackMove::Back => 0,
        StackMove::Forward => {
            let top = order.iter().rposition(|id| selected.contains(id))?;
            let above = order.get(top + 1)?;
            rest.iter().position(|id| id == above)? + 1
        }
        StackMove::Backward => {
            let bottom = order.iter().position(|id| selected.contains(id))?;
            let below = order[..bottom].last()?;
            rest.iter().position(|id| id == below)?
        }
    };
    rest.splice(at..at, block);
    (rest != order).then_some(rest)
}

fn commit_restack(session: &mut Session, order: Vec<ObjectId>) -> OpResult<()> {
    let mut deltas = Vec::new();
    for (rank, id) in order.iter().enumerate() {
        let after = rank as i32;
        let Some(before) = session.document.object(*id).map(|object| object.z_index()) else {
            continue;
        };
        if before != after {
            session.document.set_z_index(*id, after);
            deltas.push(ObjectDelta::ZIndex {
                id: *id,
                before,
                after,
            });
        }
    }
    // Leave `next_z` where it is. Compacting ranks and then lowering it
    // makes the next insert reuse a z that undo just restored.
    session.commit(CommittedEdit::ZOrder, deltas);
    OpResult::Done(())
}

impl OneShot for ReorderSelection {
    type Output = ();

    fn poll(&self, document: &Document, context: &Context) -> bool {
        self.restack(document, context).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(order) = self.restack(&session.document, &session.context) else {
            return OpResult::Rejected(crate::OpReject::PollFailed);
        };
        commit_restack(session, order)
    }
}

impl OneShot for ReorderObjectIds {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        restack_ids(document, &self.ids, self.movement).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(order) = restack_ids(&session.document, &self.ids, self.movement) else {
            return OpResult::Rejected(crate::OpReject::PollFailed);
        };
        commit_restack(session, order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{VectorPath, is_clip_group};
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, MakeClippingMask, NewObject, OpResult};
    use crate::session::Session;

    fn place(x: f32, y: f32) -> Transform2D {
        Transform2D {
            translation: Vec2::new(x, y),
            ..Transform2D::IDENTITY
        }
    }

    #[test]
    fn reorder_moves_clip_group_members_as_one_block() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let behind = match session.exec(AddObject {
            name: "Behind".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 20.0, 0.0)),
            transform: place(-40.0, 0.0),
            parent: None,
        }) {
            OpResult::Done(id) => id,
            _ => panic!("behind"),
        };
        let mask = match session.exec(AddObject {
            name: "Mask".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: place(0.0, 0.0),
            parent: None,
        }) {
            OpResult::Done(id) => id,
            _ => panic!("mask"),
        };
        let photo = match session.exec(AddObject {
            name: "Photo".into(),
            object: NewObject::Image {
                width: 40.0,
                height: 40.0,
                bytes: b"px".to_vec(),
            },
            transform: place(10.0, 10.0),
            parent: None,
        }) {
            OpResult::Done(id) => id,
            _ => panic!("photo"),
        };
        let group = match session.exec(MakeClippingMask {
            ids: vec![mask, photo],
        }) {
            OpResult::Done(id) => id,
            _ => panic!("clip"),
        };
        assert!(is_clip_group(session.document(), group));
        assert_eq!(
            session.document().object(mask).unwrap().parent(),
            Some(group)
        );
        assert_eq!(
            session.document().object(photo).unwrap().parent(),
            Some(group)
        );

        session.select_only(group);
        assert!(
            session
                .exec(ReorderSelection {
                    movement: StackMove::Back,
                })
                .is_done()
        );

        let order = session.document().stack_order();
        let positions: Vec<_> = [mask, photo, group]
            .into_iter()
            .map(|id| {
                order
                    .iter()
                    .position(|&x| x == id)
                    .expect("member in stack")
            })
            .collect();
        let min = *positions.iter().min().unwrap();
        let max = *positions.iter().max().unwrap();
        // Contiguous block of 3; `behind` sits outside it.
        assert_eq!(max - min, 2);
        assert_eq!(
            session.document().object(mask).unwrap().parent(),
            Some(group)
        );
        assert_eq!(
            session.document().object(photo).unwrap().parent(),
            Some(group)
        );
        let behind_at = order.iter().position(|&x| x == behind).unwrap();
        assert!(behind_at < min || behind_at > max);

        // Translate the group: both members must keep the same parent and move together.
        let mask_before = session
            .document()
            .object(mask)
            .unwrap()
            .transform()
            .translation;
        let photo_before = session
            .document()
            .object(photo)
            .unwrap()
            .transform()
            .translation;
        let origin = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(20.0, 20.0));
        assert!(session.invoke_translate(origin).is_done());
        let moved = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(50.0, 20.0));
        assert!(session.modal_update(moved).is_done());
        assert!(session.modal_confirm().is_done());
        let mask_after = session
            .document()
            .object(mask)
            .unwrap()
            .transform()
            .translation;
        let photo_after = session
            .document()
            .object(photo)
            .unwrap()
            .transform()
            .translation;
        assert!((mask_after.x - mask_before.x - 30.0).abs() < 0.5);
        assert!((photo_after.x - photo_before.x - 30.0).abs() < 0.5);
        assert_eq!(
            session.document().object(mask).unwrap().parent(),
            Some(group)
        );
        assert_eq!(
            session.document().object(photo).unwrap().parent(),
            Some(group)
        );
    }

    #[test]
    fn explicit_id_reorder_leaves_selection_untouched() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = match session.exec(AddObject {
            name: "a".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: place(0.0, 0.0),
            parent: None,
        }) {
            OpResult::Done(id) => id,
            _ => panic!("a"),
        };
        let b = match session.exec(AddObject {
            name: "b".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: place(0.0, 0.0),
            parent: None,
        }) {
            OpResult::Done(id) => id,
            _ => panic!("b"),
        };
        session.clear_selection();

        assert!(
            session
                .exec(ReorderObjectIds {
                    ids: vec![a],
                    movement: StackMove::Front,
                })
                .is_done()
        );
        assert!(session.selection().is_empty());
        assert_eq!(session.document().stack_order(), vec![b, a]);
        assert!(session.undo());
        assert_eq!(session.document().stack_order(), vec![a, b]);
    }
}
