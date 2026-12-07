//! `object.size` — set one object's world frame size in a single undo step.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload, ResizeMode};
use crate::math::{Transform2D, Vec2};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

const MIN_EXTENT: f32 = 8.0;
const MAX_EXTENT: f32 = 32768.0;

/// Sets the world frame width and height of `id`.
///
/// Disabled axes (see [`Payload::dimension_axes`]) keep their current extent.
/// The world center stays put. Consecutive `coalesce` edits of the same object
/// fold into one [`CommittedEdit::ObjectSize`] step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetObjectSize {
    pub id: ObjectId,
    pub width: f32,
    pub height: f32,
    pub coalesce: bool,
}

struct SizePlan {
    payload: Option<Payload>,
    transform: Transform2D,
}

fn finite_extent(value: f32) -> Option<f32> {
    if value.is_finite() && value > 0.0 {
        Some(value.clamp(MIN_EXTENT, MAX_EXTENT))
    } else {
        None
    }
}

fn plan_size(
    payload: &Payload,
    transform: Transform2D,
    width: f32,
    height: f32,
) -> Option<SizePlan> {
    let axes = payload.dimension_axes()?;
    let width = finite_extent(width)?;
    let height = finite_extent(height)?;
    let local = payload.size();
    let scale = transform.scale;
    let current = payload.frame_extent(scale);
    let target_w = if axes.width { width } else { current.x };
    let target_h = if axes.height { height } else { current.y };
    if (target_w - current.x).abs() < 0.5 && (target_h - current.y).abs() < 0.5 {
        return None;
    }

    match payload.resize_mode() {
        ResizeMode::TransformScale => {
            if local.x.abs() < 1e-4 || local.y.abs() < 1e-4 {
                return None;
            }
            let mut next = transform;
            if axes.width {
                let mag = target_w / local.x;
                next.scale.x = if scale.x < 0.0 { -mag } else { mag };
            }
            if axes.height {
                let mag = target_h / local.y;
                next.scale.y = if scale.y < 0.0 { -mag } else { mag };
            }
            (next != transform).then_some(SizePlan {
                payload: None,
                transform: next,
            })
        }
        ResizeMode::FrameBounds => {
            let mut next_payload = payload.clone();
            next_payload.set_frame_size(target_w, target_h);
            let actual = next_payload.size();
            let old_center = Vec2::new(
                transform.translation.x + local.x * 0.5,
                transform.translation.y + local.y * 0.5,
            );
            let mut next = transform;
            next.translation =
                Vec2::new(old_center.x - actual.x * 0.5, old_center.y - actual.y * 0.5);
            next.scale = Vec2::new(
                if scale.x < 0.0 { -1.0 } else { 1.0 },
                if scale.y < 0.0 { -1.0 } else { 1.0 },
            );
            let payload_changed = next_payload != *payload;
            if !payload_changed && next == transform {
                return None;
            }
            Some(SizePlan {
                payload: payload_changed.then_some(next_payload),
                transform: next,
            })
        }
    }
}

impl OneShot for SetObjectSize {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(payload) = document.object_payload(self.id) else {
            return false;
        };
        let Some(object) = document.object(self.id) else {
            return false;
        };
        plan_size(&payload, object.transform(), self.width, self.height).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before_payload) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(before_transform) = session
            .document
            .object(self.id)
            .map(|object| object.transform())
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(plan) = plan_size(&before_payload, before_transform, self.width, self.height)
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };

        if self.coalesce && session.matches_single_burst(CommittedEdit::ObjectSize, self.id) {
            if let Some(after_payload) = plan.payload.clone() {
                if !session.document.retain_payload_checked(&after_payload) {
                    return OpResult::Rejected(OpReject::PollFailed);
                }
                if let Some(amended) = session.history.amend_object_size(
                    self.id,
                    Some(after_payload.clone()),
                    plan.transform,
                ) {
                    if !session.document.replace_payload(self.id, after_payload) {
                        if let Some(previous) = amended.previous_payload {
                            let _ = session.history.amend_object_size(
                                self.id,
                                Some(previous),
                                before_transform,
                            );
                        }
                        return OpResult::Rejected(OpReject::PollFailed);
                    }
                    if !session.document.set_transform(self.id, plan.transform) {
                        return OpResult::Rejected(OpReject::PollFailed);
                    }
                    if let Some(previous) = amended.previous_payload {
                        session.document.release_payload(&previous);
                    }
                    return OpResult::Done(());
                }
                session.document.release_payload(&after_payload);
            } else if session
                .history
                .amend_object_size(self.id, None, plan.transform)
                .is_some()
            {
                if session.document.set_transform(self.id, plan.transform) {
                    return OpResult::Done(());
                }
                return OpResult::Rejected(OpReject::PollFailed);
            }
        }

        if let Some(after_payload) = plan.payload {
            session.document.retain_payload(&before_payload);
            if !session
                .document
                .replace_payload(self.id, after_payload.clone())
            {
                session.document.release_payload(&before_payload);
                return OpResult::Rejected(OpReject::PollFailed);
            }
            if !session.document.retain_payload_checked(&after_payload) {
                let _ = session
                    .document
                    .replace_payload(self.id, before_payload.clone());
                session.document.release_payload(&before_payload);
                return OpResult::Rejected(OpReject::PollFailed);
            }
            if !session.document.set_transform(self.id, plan.transform) {
                let _ = session
                    .document
                    .replace_payload(self.id, before_payload.clone());
                session.document.release_payload(&before_payload);
                session.document.release_payload(&after_payload);
                return OpResult::Rejected(OpReject::PollFailed);
            }
            session.commit_held(
                CommittedEdit::ObjectSize,
                vec![
                    ObjectDelta::Payload {
                        id: self.id,
                        before: before_payload,
                        after: after_payload,
                    },
                    ObjectDelta::Transform {
                        id: self.id,
                        before: before_transform,
                        after: plan.transform,
                    },
                ],
            );
        } else {
            if !session.document.set_transform(self.id, plan.transform) {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            session.commit(
                CommittedEdit::ObjectSize,
                vec![ObjectDelta::Transform {
                    id: self.id,
                    before: before_transform,
                    after: plan.transform,
                }],
            );
        }
        session.set_single_burst(CommittedEdit::ObjectSize, self.id, self.coalesce);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{
        Bookmark, DimensionAxes, Group, Line, NodeKind, NodePayload, Rgba, Text, VectorPath,
    };
    use crate::ops::{AddObject, NewObject};

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-3, "{a} != {b}");
    }

    fn center(session: &Session, id: ObjectId) -> Vec2 {
        let object = session.document().object(id).unwrap();
        let size = session.document().object_payload(id).unwrap().size();
        let translation = object.transform().translation;
        Vec2::new(translation.x + size.x * 0.5, translation.y + size.y * 0.5)
    }

    fn add(session: &mut Session, name: &str, object: NewObject, translation: Vec2) -> ObjectId {
        match session.exec(AddObject {
            name: name.into(),
            object,
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        }
    }

    #[test]
    fn dimension_axes_match_frame_kinds() {
        let rect = Payload::Path(VectorPath::rectangle(40.0, 20.0, 0.0));
        assert_eq!(
            rect.dimension_axes(),
            Some(DimensionAxes {
                width: true,
                height: true
            })
        );
        assert!(
            Payload::Bookmark(Bookmark::new("B", Rgba::BLACK, Rgba::BLACK))
                .dimension_axes()
                .is_none()
        );
        let (line, _) = Line::from_endpoints(Vec2::ZERO, Vec2::new(40.0, 0.0), Rgba::BLACK, 2.0);
        assert!(Payload::Line(line).dimension_axes().is_none());
        assert!(
            Payload::Group(Group::new(80.0, 40.0))
                .dimension_axes()
                .is_none()
        );

        let invert = Payload::Node(NodePayload::new(NodeKind::Invert));
        assert_eq!(
            invert.dimension_axes(),
            Some(DimensionAxes {
                width: true,
                height: false
            })
        );
        let output = Payload::Node(NodePayload::new(NodeKind::ImageOutput));
        assert_eq!(
            output.dimension_axes(),
            Some(DimensionAxes {
                width: true,
                height: true
            })
        );
    }

    #[test]
    fn scale_resize_keeps_the_center_sign_and_one_undo() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let id = add(
            &mut session,
            "box",
            NewObject::Path(VectorPath::rectangle(100.0, 40.0, 0.0)),
            Vec2::new(10.0, 20.0),
        );
        let mut flipped = session.document().object(id).unwrap().transform();
        flipped.scale = Vec2::new(-1.0, 1.0);
        assert!(session.document_mut().set_transform(id, flipped));
        let origin_center = center(&session, id);

        assert!(
            session
                .exec(SetObjectSize {
                    id,
                    width: 180.0,
                    height: 60.0,
                    coalesce: true,
                })
                .is_done()
        );
        let transform = session.document().object(id).unwrap().transform();
        near(transform.scale.x, -1.8);
        near(transform.scale.y, 1.5);
        let next_center = center(&session, id);
        near(next_center.x, origin_center.x);
        near(next_center.y, origin_center.y);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::ObjectSize)
        );

        assert!(
            session
                .exec(SetObjectSize {
                    id,
                    width: 200.0,
                    height: 80.0,
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 2);
        assert!(session.undo());
        let restored = session.document().object(id).unwrap().transform();
        near(restored.scale.x, -1.0);
        near(restored.scale.y, 1.0);
    }

    #[test]
    fn frame_resize_keeps_the_center_and_node_height_stays_measured() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let text_id = add(
            &mut session,
            "text",
            NewObject::Text(Text::new("Hi")),
            Vec2::new(30.0, 40.0),
        );
        let text_center = center(&session, text_id);
        assert!(
            session
                .exec(SetObjectSize {
                    id: text_id,
                    width: 220.0,
                    height: 90.0,
                    coalesce: false,
                })
                .is_done()
        );
        let text = session.document().object_payload(text_id).unwrap();
        let Payload::Text(text) = text else {
            panic!("text");
        };
        near(text.width, 220.0);
        near(text.height, 90.0);
        let moved = center(&session, text_id);
        near(moved.x, text_center.x);
        near(moved.y, text_center.y);

        let node_id = add(
            &mut session,
            "invert",
            NewObject::Node(NodePayload::new(NodeKind::Invert)),
            Vec2::ZERO,
        );
        let before_h = session.document().object_payload(node_id).unwrap().size().y;
        assert!(
            session
                .exec(SetObjectSize {
                    id: node_id,
                    width: 320.0,
                    height: 400.0,
                    coalesce: false,
                })
                .is_done()
        );
        let node = session.document().object_payload(node_id).unwrap();
        let Payload::Node(node) = node else {
            panic!("node");
        };
        near(node.width, 320.0);
        near(node.height, before_h);
        assert!(!node.height_locked);

        let bookmark = add(
            &mut session,
            "mark",
            NewObject::Bookmark(Bookmark::new(
                "B",
                Bookmark::DEFAULT_FILL,
                Bookmark::DEFAULT_TEXT_COLOR,
            )),
            Vec2::ZERO,
        );
        assert!(
            !session
                .exec(SetObjectSize {
                    id: bookmark,
                    width: 200.0,
                    height: 80.0,
                    coalesce: false,
                })
                .is_done()
        );
    }
}
