//! Batch transform operator (used by Bento Grid arrange and gap scrubbing).

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::Document;
use crate::math::Transform2D;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Applies updated transforms to multiple objects in one undo step (optionally coalescing).
#[derive(Clone, Debug, PartialEq)]
pub struct ApplyTransforms {
    pub updates: Vec<(ObjectId, Transform2D)>,
    pub coalesce: bool,
}

impl OneShot for ApplyTransforms {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.updates.iter().any(|(id, next)| {
            document
                .object(*id)
                .is_some_and(|object| object.transform() != *next)
        })
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let mut seen = HashSet::with_capacity(self.updates.len());
        let mut all_ids: Vec<ObjectId> = Vec::with_capacity(self.updates.len());
        let mut applied: Vec<(ObjectId, Transform2D, Transform2D)> =
            Vec::with_capacity(self.updates.len());

        for (id, after) in self.updates {
            if !seen.insert(id) {
                continue;
            }
            let Some(before) = session.document.object(id).map(|o| o.transform()) else {
                continue;
            };
            all_ids.push(id);
            if before == after {
                continue;
            }
            if session.document.set_transform(id, after) {
                applied.push((id, before, after));
            }
        }

        if applied.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        let count = applied.len();

        if self.coalesce && session.matches_multi_burst(CommittedEdit::BentoArrange, &all_ids) {
            let next_epoch = session.next_epoch + 1;
            if session.history.amend_bento_arrange(&applied, next_epoch) {
                session.next_epoch = next_epoch;
                session.epoch = next_epoch;
                return OpResult::Done(count);
            }
        }

        let deltas = applied
            .into_iter()
            .map(|(id, before, after)| ObjectDelta::Transform { id, before, after })
            .collect();
        session.commit(CommittedEdit::BentoArrange, deltas);
        session.set_multi_burst(CommittedEdit::BentoArrange, all_ids, true);
        OpResult::Done(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::VectorPath;
    use crate::math::Vec2;
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn apply_transforms_coalesces_consecutive_bento_scrubs() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(a) = session.exec(AddObject {
            name: "a".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 20.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add a");
        };
        let OpResult::Done(b) = session.exec(AddObject {
            name: "b".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 20.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add b");
        };

        let history_before = session.history().len();
        let t1_a = Transform2D {
            translation: Vec2::new(10.0, 0.0),
            ..Transform2D::IDENTITY
        };
        let t1_b = Transform2D {
            translation: Vec2::new(40.0, 0.0),
            ..Transform2D::IDENTITY
        };
        assert_eq!(
            session.exec(ApplyTransforms {
                updates: vec![(a, t1_a), (b, t1_b)],
                coalesce: false,
            }),
            OpResult::Done(2)
        );
        assert_eq!(session.history().len(), history_before + 1);

        let t2_a = Transform2D {
            translation: Vec2::new(10.0, 0.0),
            ..Transform2D::IDENTITY
        };
        let t2_b = Transform2D {
            translation: Vec2::new(56.0, 0.0),
            ..Transform2D::IDENTITY
        };
        assert_eq!(
            session.exec(ApplyTransforms {
                updates: vec![(a, t2_a), (b, t2_b)],
                coalesce: true,
            }),
            OpResult::Done(1)
        );
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::BentoArrange)
        );

        assert!(session.undo());
        assert_eq!(
            session
                .document()
                .object(b)
                .unwrap()
                .transform()
                .translation,
            Vec2::ZERO
        );
        assert!(session.redo());
        assert_eq!(
            session
                .document()
                .object(b)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(56.0, 0.0)
        );
    }
}
