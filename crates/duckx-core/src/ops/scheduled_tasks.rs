//! `scheduled_tasks.set` — replace a `ScheduledTasks` payload with optional burst coalescing.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload, ScheduledTasks};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Replaces the [`ScheduledTasks`] payload of `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetScheduledTasks {
    pub id: ObjectId,
    pub scheduled_tasks: ScheduledTasks,
    pub coalesce: bool,
}

impl OneShot for SetScheduledTasks {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::ScheduledTasks(_))
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::ScheduledTasks(self.scheduled_tasks);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::ScheduledTasks, self.id)
            && session.history.amend_single_payload(
                CommittedEdit::ScheduledTasks,
                self.id,
                after.clone(),
            )
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::ScheduledTasks,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::ScheduledTasks, self.id, self.coalesce);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Rgba;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn scheduled_tasks_edits_coalesce_and_undo_cleanly() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Scheduled Tasks".into(),
            object: NewObject::ScheduledTasks(ScheduledTasks::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add scheduled tasks");
        };

        let Payload::ScheduledTasks(mut grid) = session.document().object_payload(id).unwrap()
        else {
            panic!("scheduled tasks");
        };
        let first_task = grid.tasks[0].id;
        let orig_color = grid.tasks[0].color;
        grid.set_task_color(first_task, Rgba::new(1.0, 0.0, 0.0, 1.0));
        assert!(
            session
                .exec(SetScheduledTasks {
                    id,
                    scheduled_tasks: grid.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        grid.set_task_color(first_task, Rgba::new(0.0, 0.5, 1.0, 1.0));
        assert!(
            session
                .exec(SetScheduledTasks {
                    id,
                    scheduled_tasks: grid,
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 2);
        assert!(session.undo());
        let Payload::ScheduledTasks(undone) = session.document().object_payload(id).unwrap() else {
            panic!("scheduled tasks");
        };
        assert_eq!(undone.task(first_task).unwrap().color, orig_color);
        assert!(session.redo());
        let Payload::ScheduledTasks(redone) = session.document().object_payload(id).unwrap() else {
            panic!("scheduled tasks");
        };
        assert_eq!(
            redone.task(first_task).unwrap().color,
            Rgba::new(0.0, 0.5, 1.0, 1.0)
        );
    }
}
