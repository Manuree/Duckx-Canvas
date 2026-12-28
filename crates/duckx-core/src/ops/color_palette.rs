//! `color_palette.set` — replace a `ColorPalette` payload with burst coalescing.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{ColorPalette, Document, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Replaces the [`ColorPalette`] payload of `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetColorPalette {
    pub id: ObjectId,
    pub palette: ColorPalette,
    pub coalesce: bool,
}

impl OneShot for SetColorPalette {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::ColorPalette(_))
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut palette = self.palette;
        palette.recompute_size();
        let after = Payload::ColorPalette(palette);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::ColorPalette, self.id)
            && session
                .history
                .amend_single_payload(CommittedEdit::ColorPalette, self.id, after.clone())
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::ColorPalette,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::ColorPalette, self.id, self.coalesce);
        OpResult::Done(())
    }
}
