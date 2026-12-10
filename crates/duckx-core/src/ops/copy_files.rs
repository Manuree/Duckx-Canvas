//! `copy_files.set` — replace a `CopyFiles` payload with optional burst coalescing.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{CopyFiles, Document, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Replaces the [`CopyFiles`] payload of `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetCopyFiles {
    pub id: ObjectId,
    pub copy_files: CopyFiles,
    pub coalesce: bool,
}

impl OneShot for SetCopyFiles {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::CopyFiles(_))
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::CopyFiles(self.copy_files);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::CopyFiles, self.id)
            && session.history.amend_single_payload(
                CommittedEdit::CopyFiles,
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
            CommittedEdit::CopyFiles,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::CopyFiles, self.id, self.coalesce);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::CopyFilesMode;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn copy_files_edits_coalesce_and_undo_cleanly() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Copy Files 1".into(),
            object: NewObject::CopyFiles(CopyFiles::with_label("Copy Files 1")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add copy files");
        };

        let Payload::CopyFiles(mut cf) = session.document().object_payload(id).unwrap() else {
            panic!("copy files");
        };
        cf.from_path = "C:/src".into();
        cf.mode = CopyFilesMode::All;
        assert!(
            session
                .exec(SetCopyFiles {
                    id,
                    copy_files: cf.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        cf.to_path = "D:/dst".into();
        assert!(
            session
                .exec(SetCopyFiles {
                    id,
                    copy_files: cf,
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 2);
        assert!(session.undo());
        let Payload::CopyFiles(undone) = session.document().object_payload(id).unwrap() else {
            panic!("copy files");
        };
        assert_eq!(undone.from_path.as_ref(), "");
        assert_eq!(undone.to_path.as_ref(), "");
        assert!(session.redo());
        let Payload::CopyFiles(redone) = session.document().object_payload(id).unwrap() else {
            panic!("copy files");
        };
        assert_eq!(redone.from_path.as_ref(), "C:/src");
        assert_eq!(redone.to_path.as_ref(), "D:/dst");
        assert_eq!(redone.mode, CopyFilesMode::All);
    }
}
