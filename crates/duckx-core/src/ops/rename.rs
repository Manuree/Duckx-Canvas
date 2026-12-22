//! `object.rename` — undoable object rename.

use crate::ObjectId;
use crate::context::Context;
use crate::data::Document;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Renames `id` to the trimmed `name`, returning `true` when the name changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameObject {
    pub id: ObjectId,
    pub name: String,
}

impl OneShot for RenameObject {
    type Output = bool;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        document.object(self.id).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<bool> {
        let Some(before) = session
            .document
            .object(self.id)
            .map(|object| object.name().to_string())
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let trimmed = self.name.trim();
        let allow_empty = session.document.is_reroute(self.id);
        if (trimmed.is_empty() && !allow_empty) || trimmed == before {
            return OpResult::Done(false);
        }
        let after = trimmed.to_string();
        if !session.document.set_name(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Rename,
            vec![ObjectDelta::Name {
                id: self.id,
                before,
                after,
            }],
        );
        OpResult::Done(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Frame;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn rename_object_commits_undoes_redoes_and_bumps_generation() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Frame 1".to_string(),
            object: NewObject::Frame(Frame::new(320.0, 240.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add frame failed");
        };
        let gen0 = session.document().object(id).unwrap().generation();

        assert_eq!(
            session.exec(RenameObject {
                id,
                name: "  Hero Frame  ".to_string(),
            }),
            OpResult::Done(true)
        );
        assert_eq!(session.document().object(id).unwrap().name(), "Hero Frame");
        let gen1 = session.document().object(id).unwrap().generation();
        assert!(gen1 > gen0);

        assert!(session.undo());
        assert_eq!(session.document().object(id).unwrap().name(), "Frame 1");

        assert!(session.redo());
        assert_eq!(session.document().object(id).unwrap().name(), "Hero Frame");
    }

    #[test]
    fn rename_object_ignores_empty_or_unchanged_and_rejects_missing() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Frame 1".to_string(),
            object: NewObject::Frame(Frame::new(320.0, 240.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add frame failed");
        };
        let depth_before = session.history().len();

        assert_eq!(
            session.exec(RenameObject {
                id,
                name: "   ".to_string(),
            }),
            OpResult::Done(false)
        );
        assert_eq!(
            session.exec(RenameObject {
                id,
                name: " Frame 1 ".to_string(),
            }),
            OpResult::Done(false)
        );
        assert_eq!(session.document().object(id).unwrap().name(), "Frame 1");
        assert_eq!(session.history().len(), depth_before);

        assert_eq!(
            session.exec(RenameObject {
                id: ObjectId::from_parts(999, 1).unwrap(),
                name: "Other".to_string(),
            }),
            OpResult::Rejected(OpReject::PollFailed)
        );
    }

    #[test]
    fn rename_object_allows_clearing_reroute_name_to_empty() {
        use crate::data::{NodeKind, NodePayload};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Reroute".to_string(),
            object: NewObject::Node(NodePayload::new(NodeKind::Reroute)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add reroute failed");
        };

        assert_eq!(
            session.exec(RenameObject {
                id,
                name: "Image".to_string(),
            }),
            OpResult::Done(true)
        );
        assert_eq!(session.document().object(id).unwrap().name(), "Image");

        assert_eq!(
            session.exec(RenameObject {
                id,
                name: "   ".to_string(),
            }),
            OpResult::Done(true)
        );
        assert_eq!(session.document().object(id).unwrap().name(), "");

        let depth_before = session.history().len();
        assert_eq!(
            session.exec(RenameObject {
                id,
                name: String::new(),
            }),
            OpResult::Done(false)
        );
        assert_eq!(session.history().len(), depth_before);

        assert!(session.undo());
        assert_eq!(session.document().object(id).unwrap().name(), "Image");

        assert!(session.redo());
        assert_eq!(session.document().object(id).unwrap().name(), "");
    }
}
