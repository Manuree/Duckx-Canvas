//! History-tracked metadata operators for objects and documents.

use crate::ObjectId;
use crate::context::Context;
use crate::data::Document;
use crate::ops::history::{CommittedEdit, ObjectDelta};
use crate::ops::{OneShot, OpReject, OpResult};
use crate::session::Session;

/// Sets or removes one namespaced metadata key on an object in a single undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct SetObjectMeta {
    pub id: ObjectId,
    pub key: String,
    pub value: Option<serde_json::Value>,
}

impl OneShot for SetObjectMeta {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        !self.key.trim().is_empty() && document.object(self.id).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(obj) = session.document.object(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let before = obj.meta_get(&self.key).cloned();
        if before == self.value {
            return OpResult::Done(());
        }
        if !session
            .document
            .set_object_meta(self.id, self.key.clone(), self.value.clone())
        {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Metadata,
            vec![ObjectDelta::ObjectMeta {
                id: self.id,
                key: self.key,
                before,
                after: self.value,
            }],
        );
        OpResult::Done(())
    }
}

/// Sets or removes one namespaced metadata key on the document in a single undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct SetDocumentMeta {
    pub key: String,
    pub value: Option<serde_json::Value>,
}

impl OneShot for SetDocumentMeta {
    type Output = ();

    fn poll(&self, _document: &Document, _context: &Context) -> bool {
        !self.key.trim().is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let before = session.document.meta_get(&self.key).cloned();
        if before == self.value {
            return OpResult::Done(());
        }
        if !session
            .document
            .set_meta(self.key.clone(), self.value.clone())
        {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Metadata,
            vec![ObjectDelta::DocumentMeta {
                key: self.key,
                before,
                after: self.value,
            }],
        );
        OpResult::Done(())
    }
}
