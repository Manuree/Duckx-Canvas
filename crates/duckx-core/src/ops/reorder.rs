//! `object.z_order`: restack the selection.

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::Document;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReorderSelection {
    pub movement: StackMove,
}

impl ReorderSelection {
    /// The new back-to-front order, or `None` when the stack would not change.
    fn restack(self, document: &Document, context: &Context) -> Option<Vec<ObjectId>> {
        let selected: HashSet<ObjectId> = context.selection().iter().collect();
        restack(&document.stack_order(), &selected, self.movement)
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

impl OneShot for ReorderSelection {
    type Output = ();

    fn poll(&self, document: &Document, context: &Context) -> bool {
        self.restack(document, context).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(order) = self.restack(&session.document, &session.context) else {
            return OpResult::Rejected(crate::OpReject::PollFailed);
        };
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
}
