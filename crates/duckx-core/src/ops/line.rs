//! `line.set` — replace a line payload in one undo step (with burst coalescing).

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Line, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Writes `line` onto `id`. Consecutive style edits on the same line coalesce when `coalesce` is set.
#[derive(Clone, Debug, PartialEq)]
pub struct SetLine {
    pub id: ObjectId,
    pub line: Line,
    pub coalesce: bool,
}

impl OneShot for SetLine {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload(self.id), Some(Payload::Line(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(Payload::Line(before)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::Line(self.line);
        if after == Payload::Line(before.clone()) {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::Line, self.id)
            && session.history.amend_line(self.id, after.clone(), None)
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Line,
            vec![ObjectDelta::Payload {
                id: self.id,
                before: Payload::Line(before),
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::Line, self.id, self.coalesce);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Rgba;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};
    use crate::session::Session;

    #[test]
    fn coalesced_line_style_edits_form_one_undo_step() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let (line, translation) = Line::from_endpoints(
            Vec2::new(10.0, 20.0),
            Vec2::new(110.0, 20.0),
            Rgba::BLACK,
            2.0,
        );
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Line 1".into(),
            object: NewObject::Line(line),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add line");
        };

        let before_len = session.history().len();
        for w in [4.0, 8.0] {
            let Payload::Line(mut l) = session.document().object_payload(id).unwrap() else {
                panic!("expected line");
            };
            l.set_stroke_width(w);
            l.arrow_end = true;
            assert!(
                session
                    .exec(SetLine {
                        id,
                        line: l,
                        coalesce: true,
                    })
                    .is_done()
            );
        }
        assert_eq!(session.history().len(), before_len + 1);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Line));

        assert!(session.undo());
        let Payload::Line(undone) = session.document().object_payload(id).unwrap() else {
            panic!("expected line");
        };
        assert!((undone.stroke_width - 2.0).abs() < 1e-4);
        assert!(!undone.arrow_end);

        assert!(session.redo());
        let Payload::Line(redone) = session.document().object_payload(id).unwrap() else {
            panic!("expected line");
        };
        assert!((redone.stroke_width - 8.0).abs() < 1e-4);
        assert!(redone.arrow_end);
    }
}
