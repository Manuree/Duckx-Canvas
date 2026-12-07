//! `text.set` — content and style of one text object.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload, Text};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpResult};
use crate::session::Session;

/// Replaces the text payload of `id`.
///
/// When `coalesce` is set and this session is still amending that object's
/// text step, the newest history entry is rewritten instead of pushing another.
#[derive(Clone, Debug, PartialEq)]
pub struct SetText {
    pub id: ObjectId,
    pub text: Text,
    pub coalesce: bool,
}

impl OneShot for SetText {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload(self.id), Some(Payload::Text(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(crate::ops::OpReject::PollFailed);
        };
        let after = Payload::Text(self.text);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::Text, self.id)
            && session
                .history
                .amend_single_payload(CommittedEdit::Text, self.id, after.clone())
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(crate::ops::OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Text,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::Text, self.id, self.coalesce);
        OpResult::Done(())
    }
}
