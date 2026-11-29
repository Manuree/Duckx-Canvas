//! `path.set` — replace a path and keep its bounds origin at `(0, 0)`.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload, VectorPath};
use crate::math::Vec2;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpResult};
use crate::session::Session;

/// Writes `path` onto `id` and shifts the local box so its bounds minimum is the origin.
///
/// Translation is adjusted so every point keeps the world position it had under the
/// previous box center, including when scale is not 1. One call is one undo step
/// unless `coalesce` is set and this session is still amending that object's path.
#[derive(Clone, Debug, PartialEq)]
pub struct SetPath {
    pub id: ObjectId,
    pub path: VectorPath,
    pub coalesce: bool,
}

impl OneShot for SetPath {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.path.points.len() >= 2
            && matches!(document.object_payload(self.id), Some(Payload::Path(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(Payload::Path(before_path)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(crate::ops::OpReject::PollFailed);
        };
        let Some(before_transform) = session
            .document
            .object(self.id)
            .map(|object| object.transform())
        else {
            return OpResult::Rejected(crate::ops::OpReject::PollFailed);
        };
        let old_pivot = Vec2::new(before_path.size().x * 0.5, before_path.size().y * 0.5);
        let mut path = self.path;
        let shift = path.shift_to_origin();
        let new_pivot = Vec2::new(path.size().x * 0.5, path.size().y * 0.5);
        // `map_point` scales around the box center, then adds `translation`.
        // Moving the center by `pivot_delta` and the points by `shift` must
        // cancel, including when scale is not 1.
        let pivot_delta = Vec2::new(old_pivot.x - new_pivot.x, old_pivot.y - new_pivot.y);
        let rotated = before_transform
            .map_vector(Vec2::new(shift.x - pivot_delta.x, shift.y - pivot_delta.y));
        let mut after_transform = before_transform;
        after_transform.translation.x += pivot_delta.x + rotated.x;
        after_transform.translation.y += pivot_delta.y + rotated.y;
        let after = Payload::Path(path);
        if after == Payload::Path(before_path.clone()) && after_transform == before_transform {
            return OpResult::Done(());
        }
        let transform_edit = (after_transform != before_transform).then_some(after_transform);
        if self.coalesce
            && session.path_burst == Some(self.id)
            && session
                .history
                .amend_path(self.id, after.clone(), transform_edit)
        {
            session.document.replace_payload(self.id, after);
            if let Some(transform) = transform_edit {
                session.document.set_transform(self.id, transform);
            }
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(crate::ops::OpReject::PollFailed);
        }
        if after_transform != before_transform {
            session.document.set_transform(self.id, after_transform);
        }
        let mut deltas = vec![ObjectDelta::Payload {
            id: self.id,
            before: Payload::Path(before_path),
            after,
        }];
        if after_transform != before_transform {
            deltas.push(ObjectDelta::Transform {
                id: self.id,
                before: before_transform,
                after: after_transform,
            });
        }
        session.commit(CommittedEdit::Path, deltas);
        session.path_burst = self.coalesce.then_some(self.id);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};
    use crate::session::Session;
    use crate::{PathPoint, VectorPath};

    #[test]
    fn a_point_outside_the_box_renormalizes_on_confirm_and_undoes() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let id = match session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let generation = session.document().object(id).unwrap().generation();
        let mut path = match session.document().object_payload(id).unwrap() {
            Payload::Path(path) => path,
            other => panic!("expected a path, got {other:?}"),
        };
        path.points[0].anchor = Vec2::new(-4.0, 1.0);
        assert!(
            session
                .exec(SetPath {
                    id,
                    path,
                    coalesce: false,
                })
                .is_done()
        );
        let transform = session.document().object(id).unwrap().transform();
        assert!((transform.translation.x + 4.0).abs() < 1e-4);
        assert!((transform.translation.y - 0.0).abs() < 1e-4);
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert!((path.bounds().min.x).abs() < 1e-4);
        assert!((path.bounds().min.y).abs() < 1e-4);
        assert!(session.document().object(id).unwrap().generation() > generation);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Path));
        assert!(session.undo());
        assert_eq!(
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation,
            Vec2::ZERO
        );
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(path.points[0].anchor, Vec2::new(0.0, 0.0));
    }

    #[test]
    fn a_scaled_point_keeps_its_world_position_when_bounds_change() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let id = match session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D {
                scale: Vec2::new(2.0, 2.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let mut path = match session.document().object_payload(id).unwrap() {
            Payload::Path(path) => path,
            other => panic!("expected a path, got {other:?}"),
        };
        let moved = Vec2::new(-4.0, 1.0);
        let before = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .map_point(moved, path.size());
        path.points[0].anchor = moved;
        assert!(
            session
                .exec(SetPath {
                    id,
                    path,
                    coalesce: false,
                })
                .is_done()
        );
        let object = session.document().object(id).unwrap();
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        let after = object
            .transform()
            .map_point(path.points[0].anchor, path.size());
        assert!((after.x - before.x).abs() < 1e-3);
        assert!((after.y - before.y).abs() < 1e-3);
        assert!((after.x + 13.0).abs() < 1e-3);
        assert!((after.y + 3.0).abs() < 1e-3);
    }

    #[test]
    fn deleting_down_to_one_point_is_rejected() {
        let mut session = Session::new(Vec2::new(40.0, 40.0));
        let id = match session.exec(AddObject {
            name: "line".into(),
            object: NewObject::Path(
                VectorPath::try_new(
                    vec![
                        PathPoint::corner(Vec2::new(0.0, 0.0)),
                        PathPoint::corner(Vec2::new(8.0, 0.0)),
                    ],
                    false,
                )
                .unwrap(),
            ),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let short = VectorPath::from_parts(vec![PathPoint::corner(Vec2::ZERO)], false);
        assert!(matches!(
            session.exec(SetPath {
                id,
                path: short,
                coalesce: false,
            }),
            OpResult::Rejected(_)
        ));
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(path.points.len(), 2);
    }

    #[test]
    fn coalesced_style_edits_are_one_undo_step() {
        let mut session = Session::new(Vec2::new(40.0, 40.0));
        let id = match session.exec(AddObject {
            name: "line".into(),
            object: NewObject::Path(
                VectorPath::try_new(
                    vec![
                        PathPoint::corner(Vec2::ZERO),
                        PathPoint::corner(Vec2::new(8.0, 0.0)),
                    ],
                    false,
                )
                .unwrap(),
            ),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let before = session.history.len();
        for width in [1.0, 4.0] {
            let Payload::Path(mut path) = session.document().object_payload(id).unwrap() else {
                panic!("expected a path");
            };
            path.stroke_width = width;
            assert!(
                session
                    .exec(SetPath {
                        id,
                        path,
                        coalesce: true,
                    })
                    .is_done()
            );
        }
        assert_eq!(session.history.len(), before + 1);
        assert!(session.undo());
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(path.stroke_width, 0.0);
    }

    #[test]
    fn coalesced_corner_radius_edits_keep_transform_and_undo_redo() {
        let mut session = Session::new(Vec2::new(100.0, 100.0));
        let initial_transform = Transform2D {
            translation: Vec2::new(12.0, 18.0),
            rotation: 0.25,
            scale: Vec2::new(2.0, 1.5),
        };
        let id = match session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 20.0, 0.0)),
            transform: initial_transform,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let before_len = session.history().len();
        for radius in [6.0, 12.0] {
            let Payload::Path(mut path) = session.document().object_payload(id).unwrap() else {
                panic!("expected a path");
            };
            path.corner_radius = radius;
            assert!(
                session
                    .exec(SetPath {
                        id,
                        path,
                        coalesce: true,
                    })
                    .is_done()
            );
        }
        assert_eq!(session.history().len(), before_len + 1);
        assert_eq!(
            session.document().object(id).unwrap().transform(),
            initial_transform
        );
        let Payload::Path(edited) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert!((edited.corner_radius - 12.0).abs() < 1e-4);

        assert!(session.undo());
        assert_eq!(
            session.document().object(id).unwrap().transform(),
            initial_transform
        );
        let Payload::Path(undone) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(undone.corner_radius, 0.0);

        assert!(session.redo());
        let Payload::Path(redone) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert!((redone.corner_radius - 12.0).abs() < 1e-4);
    }
}
