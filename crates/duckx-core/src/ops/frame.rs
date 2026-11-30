//! Explicit frame membership. Overlap never parents an object by itself.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, is_frame};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Sets the parent of each object. A parent must be a frame, and a frame cannot be parented.
#[derive(Clone, Debug, PartialEq)]
pub struct SetParents {
    pub changes: Vec<(ObjectId, Option<ObjectId>)>,
}

impl OneShot for SetParents {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.changes.iter().any(|(id, parent)| {
            document.object(*id).is_some()
                && document.object(*id).and_then(|object| object.parent()) != *parent
                && parent_is_allowed(document, *id, *parent)
        })
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let mut deltas = Vec::new();
        for (id, parent) in &self.changes {
            if !parent_is_allowed(&session.document, *id, *parent) {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            let Some(before) = session.document.object(*id).map(|object| object.parent()) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            if before == *parent {
                continue;
            }
            if session.document.set_parent(*id, *parent).is_err() {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            deltas.push(ObjectDelta::Parent {
                id: *id,
                before,
                after: *parent,
            });
        }
        let count = deltas.len();
        if count == 0 {
            return OpResult::Done(0);
        }
        session.commit(CommittedEdit::Parent, deltas);
        OpResult::Done(count)
    }
}

fn parent_is_allowed(document: &Document, id: ObjectId, parent: Option<ObjectId>) -> bool {
    if document.object(id).is_none() || is_frame(document, id) {
        return false;
    }
    match parent {
        Some(parent) => document.object(parent).is_some() && is_frame(document, parent),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Frame, frames_fully_containing};
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};
    use crate::session::Session;

    fn place(x: f32, y: f32) -> Transform2D {
        Transform2D {
            translation: Vec2::new(x, y),
            ..Transform2D::IDENTITY
        }
    }

    #[test]
    fn overlap_does_not_parent_until_set_parents_and_hit_prefers_the_object() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(rect) = session.exec(AddObject {
            name: "Box".into(),
            object: NewObject::Path(crate::data::VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: place(40.0, 40.0),
            parent: None,
        }) else {
            panic!("rect");
        };
        let OpResult::Done(frame) = session.exec(AddObject {
            name: "Frame 1".into(),
            object: NewObject::Frame(Frame::new(200.0, 200.0)),
            transform: place(0.0, 0.0),
            parent: None,
        }) else {
            panic!("frame");
        };
        assert_eq!(session.document().object(rect).unwrap().parent(), None);
        assert_eq!(
            frames_fully_containing(session.document(), rect),
            vec![frame]
        );
        assert_eq!(
            session.document().hit_test(Vec2::new(50.0, 50.0)),
            Some(rect)
        );
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(frame)
        );

        let OpResult::Done(outside) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Path(crate::data::VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: place(180.0, 180.0),
            parent: None,
        }) else {
            panic!("outside");
        };
        assert!(frames_fully_containing(session.document(), outside).is_empty());

        assert!(
            session
                .exec(SetParents {
                    changes: vec![(rect, Some(frame))],
                })
                .is_done()
        );
        assert_eq!(
            session.document().object(rect).unwrap().parent(),
            Some(frame)
        );
        assert!(session.undo());
        assert_eq!(session.document().object(rect).unwrap().parent(), None);
        assert!(matches!(
            session.exec(SetParents {
                changes: vec![(frame, Some(rect))],
            }),
            OpResult::Rejected(_)
        ));
    }
}
