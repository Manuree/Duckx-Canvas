//! `bookmark.set` — replace a `Bookmark` payload with burst coalescing.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Bookmark, Document, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Replaces the [`Bookmark`] payload of `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetBookmark {
    pub id: ObjectId,
    pub bookmark: Bookmark,
    pub coalesce: bool,
}

impl OneShot for SetBookmark {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload(self.id), Some(Payload::Bookmark(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::Bookmark(self.bookmark);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::Bookmark, self.id)
            && session
                .history
                .amend_single_payload(CommittedEdit::Bookmark, self.id, after.clone())
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Bookmark,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::Bookmark, self.id, self.coalesce);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn bookmark_edits_coalesce_and_undo_cleanly() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Bookmark".into(),
            object: NewObject::Bookmark(Bookmark::new(
                "Bookmark 1",
                Bookmark::DEFAULT_FILL,
                Bookmark::DEFAULT_TEXT_COLOR,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add bookmark");
        };

        let Payload::Bookmark(mut bm) = session.document().object_payload(id).unwrap() else {
            panic!("bookmark");
        };
        bm.set_label("Section A");
        assert!(
            session
                .exec(SetBookmark {
                    id,
                    bookmark: bm.clone(),
                    coalesce: true
                })
                .is_done()
        );
        bm.set_label("Section Alpha");
        assert!(
            session
                .exec(SetBookmark {
                    id,
                    bookmark: bm,
                    coalesce: true
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 2);
        assert!(session.undo());
        let Payload::Bookmark(undone) = session.document().object_payload(id).unwrap() else {
            panic!("bookmark");
        };
        assert_eq!(undone.label.as_ref(), "Bookmark 1");
        assert!(session.redo());
        let Payload::Bookmark(redone) = session.document().object_payload(id).unwrap() else {
            panic!("bookmark");
        };
        assert_eq!(redone.label.as_ref(), "Section Alpha");
    }
}
