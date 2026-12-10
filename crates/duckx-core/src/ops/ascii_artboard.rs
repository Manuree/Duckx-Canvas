//! `ascii_artboard.set` — replace an `AsciiArtboard` payload with optional burst coalescing.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{AsciiArtboard, Document, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Replaces the [`AsciiArtboard`] payload of `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetAsciiArtboard {
    pub id: ObjectId,
    pub ascii: AsciiArtboard,
    pub coalesce: bool,
}

impl OneShot for SetAsciiArtboard {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::AsciiArtboard(_))
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::AsciiArtboard(self.ascii);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::AsciiArtboard, self.id)
            && session.history.amend_single_payload(
                CommittedEdit::AsciiArtboard,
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
            CommittedEdit::AsciiArtboard,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::AsciiArtboard, self.id, self.coalesce);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::pen_stamp;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn ascii_edits_coalesce_and_undo_cleanly() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Ascii Artboard".into(),
            object: NewObject::AsciiArtboard(AsciiArtboard::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ascii");
        };

        let Payload::AsciiArtboard(mut board) = session.document().object_payload(id).unwrap()
        else {
            panic!("ascii payload");
        };
        pen_stamp(&mut board, 1, 1, 'A');
        assert!(
            session
                .exec(SetAsciiArtboard {
                    id,
                    ascii: board.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        pen_stamp(&mut board, 2, 1, 'B');
        assert!(
            session
                .exec(SetAsciiArtboard {
                    id,
                    ascii: board,
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 2);
        assert!(session.undo());
        let Payload::AsciiArtboard(undone) = session.document().object_payload(id).unwrap() else {
            panic!("ascii payload");
        };
        assert_eq!(undone.char_at(1, 1), ' ');
        assert!(session.redo());
        let Payload::AsciiArtboard(redone) = session.document().object_payload(id).unwrap() else {
            panic!("ascii payload");
        };
        assert_eq!(redone.char_at(1, 1), 'A');
        assert_eq!(redone.char_at(2, 1), 'B');
    }
}
