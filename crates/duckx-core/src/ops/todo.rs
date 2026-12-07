//! `todo.set` — replace a `TodoList` payload with optional burst coalescing.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload, TodoList};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Replaces the [`TodoList`] payload of `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetTodoList {
    pub id: ObjectId,
    pub todo_list: TodoList,
    pub coalesce: bool,
}

impl OneShot for SetTodoList {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload(self.id), Some(Payload::TodoList(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::TodoList(self.todo_list);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::TodoList, self.id)
            && session
                .history
                .amend_single_payload(CommittedEdit::TodoList, self.id, after.clone())
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::TodoList,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::TodoList, self.id, self.coalesce);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn todo_edits_coalesce_and_undo_cleanly() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Todo List".into(),
            object: NewObject::TodoList(TodoList::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add todo list");
        };

        let Payload::TodoList(mut todo) = session.document().object_payload(id).unwrap() else {
            panic!("todo list");
        };
        let first_id = todo.tasks[0].id;
        todo.set_task_detail(first_id, "Step A");
        assert!(
            session
                .exec(SetTodoList {
                    id,
                    todo_list: todo.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        todo.set_task_detail(first_id, "Step Alpha");
        assert!(
            session
                .exec(SetTodoList {
                    id,
                    todo_list: todo,
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 2);
        assert!(session.undo());
        let Payload::TodoList(undone) = session.document().object_payload(id).unwrap() else {
            panic!("todo list");
        };
        assert_eq!(undone.task(first_id).unwrap().detail.as_ref(), "");
        assert!(session.redo());
        let Payload::TodoList(redone) = session.document().object_payload(id).unwrap() else {
            panic!("todo list");
        };
        assert_eq!(redone.task(first_id).unwrap().detail.as_ref(), "Step Alpha");
    }
}
