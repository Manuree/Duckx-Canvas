//! `object.add` (ROADMAP 2.4).

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Text, VectorPath};
use crate::math::Transform2D;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Kind-specific payload for [`AddObject`].
#[derive(Clone, Debug, PartialEq)]
pub enum NewObject {
    Path(VectorPath),
    Image {
        width: f32,
        height: f32,
        bytes: Vec<u8>,
    },
    Text(Text),
}

/// Inserts one path, image, or text box and selects it.
#[derive(Clone, Debug, PartialEq)]
pub struct AddObject {
    pub name: String,
    pub object: NewObject,
    pub transform: Transform2D,
    pub parent: Option<ObjectId>,
}

impl OneShot for AddObject {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        match self.parent {
            Some(parent) => document.object(parent).is_some(),
            None => true,
        }
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        let result = match self.object {
            NewObject::Path(path) => {
                session
                    .document
                    .add_path(self.name, path, self.transform, self.parent)
            }
            NewObject::Image {
                width,
                height,
                bytes,
            } => session.document.add_image(
                self.name,
                width,
                height,
                &bytes,
                self.transform,
                self.parent,
            ),
            NewObject::Text(text) => {
                session
                    .document
                    .add_text(self.name, text, self.transform, self.parent)
            }
        };
        match result {
            Ok(id) => {
                let state = session
                    .document
                    .snapshot(id)
                    .expect("inserted object has a payload");
                session.select_only(id);
                session.commit(
                    CommittedEdit::ObjectAdd,
                    vec![ObjectDelta::Add { id, state }],
                );
                OpResult::Done(id)
            }
            Err(err) => OpResult::Rejected(OpReject::Document(err)),
        }
    }
}
