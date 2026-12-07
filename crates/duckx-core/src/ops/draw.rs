//! `draw.set` — replace a draw layer and normalize bounds, or remove it when empty.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Draw, Payload};
use crate::math::Vec2;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Writes `draw` onto `id`, normalizing local stroke coordinates and preserving world position.
///
/// If `draw.strokes` is empty (for instance after erasing the last stroke), the object is
/// removed in one [`CommittedEdit::Draw`] undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct SetDraw {
    pub id: ObjectId,
    pub draw: Draw,
    pub coalesce: bool,
}

impl OneShot for SetDraw {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let valid =
            self.draw.strokes.is_empty() || self.draw.strokes.iter().all(|s| !s.points.is_empty());
        valid && matches!(document.object_payload(self.id), Some(Payload::Draw(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        if self.draw.strokes.is_empty() {
            let Some(state) = session.document.snapshot(self.id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            if !session.remove_object(self.id) {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            session.commit(
                CommittedEdit::Draw,
                vec![ObjectDelta::Remove { id: self.id, state }],
            );
            session.clear_burst();
            return OpResult::Done(());
        }

        let Some(Payload::Draw(before_draw)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(before_transform) = session
            .document
            .object(self.id)
            .map(|object| object.transform())
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let old_pivot = Vec2::new(before_draw.size.x * 0.5, before_draw.size.y * 0.5);
        let mut draw = self.draw;
        let shift = draw.normalize();
        let new_pivot = Vec2::new(draw.size.x * 0.5, draw.size.y * 0.5);
        let pivot_delta = Vec2::new(old_pivot.x - new_pivot.x, old_pivot.y - new_pivot.y);
        let rotated = before_transform
            .map_vector(Vec2::new(shift.x - pivot_delta.x, shift.y - pivot_delta.y));
        let mut after_transform = before_transform;
        after_transform.translation.x += pivot_delta.x + rotated.x;
        after_transform.translation.y += pivot_delta.y + rotated.y;

        let after = Payload::Draw(draw);
        if after == Payload::Draw(before_draw.clone()) && after_transform == before_transform {
            return OpResult::Done(());
        }
        let transform_edit = (after_transform != before_transform).then_some(after_transform);
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::Draw, self.id)
            && session
                .history
                .amend_draw(self.id, after.clone(), transform_edit)
        {
            session.document.replace_payload(self.id, after);
            if let Some(transform) = transform_edit {
                session.document.set_transform(self.id, transform);
            }
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        if after_transform != before_transform {
            session.document.set_transform(self.id, after_transform);
        }
        let mut deltas = vec![ObjectDelta::Payload {
            id: self.id,
            before: Payload::Draw(before_draw),
            after,
        }];
        if after_transform != before_transform {
            deltas.push(ObjectDelta::Transform {
                id: self.id,
                before: before_transform,
                after: after_transform,
            });
        }
        session.commit(CommittedEdit::Draw, deltas);
        session.set_single_burst(CommittedEdit::Draw, self.id, self.coalesce);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{DrawStroke, Rgba};
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};
    use crate::session::Session;

    fn sample_draw() -> (Draw, Vec2) {
        Draw::from_stroke(DrawStroke {
            points: vec![Vec2::new(10.0, 20.0), Vec2::new(50.0, 60.0)],
            color: Rgba::BLACK,
            width: 4.0,
            dashed: false,
            dash_length: 6.0,
            dash_gap: 6.0,
        })
        .unwrap()
    }

    #[test]
    fn appending_stroke_preserves_existing_world_coordinates_and_undoes() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let (draw, translation) = sample_draw();
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Draw 1".into(),
            object: NewObject::Draw(draw),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add draw");
        };
        let transform0 = session.document().object(id).unwrap().transform();
        let Payload::Draw(mut draw1) = session.document().object_payload(id).unwrap() else {
            panic!("expected draw");
        };
        let first_pt_world_before = transform0.map_point(draw1.strokes[0].points[0], draw1.size);
        let new_world_pt = Vec2::new(-20.0, -10.0);
        let new_local_pt = transform0.unmap_point(new_world_pt, draw1.size);
        draw1.strokes.push(DrawStroke {
            points: vec![
                new_local_pt,
                Vec2::new(new_local_pt.x + 10.0, new_local_pt.y),
            ],
            color: Rgba::BLACK,
            width: 4.0,
            dashed: false,
            dash_length: 6.0,
            dash_gap: 6.0,
        });
        assert!(
            session
                .exec(SetDraw {
                    id,
                    draw: draw1,
                    coalesce: false,
                })
                .is_done()
        );
        let transform1 = session.document().object(id).unwrap().transform();
        let Payload::Draw(draw_after) = session.document().object_payload(id).unwrap() else {
            panic!("expected draw");
        };
        let first_pt_world_after =
            transform1.map_point(draw_after.strokes[0].points[0], draw_after.size);
        assert!((first_pt_world_after.x - first_pt_world_before.x).abs() < 1e-3);
        assert!((first_pt_world_after.y - first_pt_world_before.y).abs() < 1e-3);
        let appended_world = transform1.map_point(draw_after.strokes[1].points[0], draw_after.size);
        assert!((appended_world.x - new_world_pt.x).abs() < 1e-3);
        assert!((appended_world.y - new_world_pt.y).abs() < 1e-3);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Draw));

        assert!(session.undo());
        let Payload::Draw(undone) = session.document().object_payload(id).unwrap() else {
            panic!("expected draw");
        };
        assert_eq!(undone.strokes.len(), 1);
    }

    #[test]
    fn erasing_last_stroke_removes_object_and_undoes() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let (draw, translation) = sample_draw();
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Draw 1".into(),
            object: NewObject::Draw(draw),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add draw");
        };
        let Payload::Draw(mut empty_draw) = session.document().object_payload(id).unwrap() else {
            panic!("expected draw");
        };
        empty_draw.strokes.clear();
        assert!(
            session
                .exec(SetDraw {
                    id,
                    draw: empty_draw,
                    coalesce: false,
                })
                .is_done()
        );
        assert!(session.document().object(id).is_none());
        assert!(session.selection().is_empty());
        assert!(session.undo());
        assert!(session.document().object(id).is_some());
    }

    #[test]
    fn coalesced_draw_style_edits_form_one_undo_step() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let (draw, translation) = sample_draw();
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Draw 1".into(),
            object: NewObject::Draw(draw),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add draw");
        };
        let before_len = session.history().len();
        for w in [6.0, 12.0] {
            let Payload::Draw(mut d) = session.document().object_payload(id).unwrap() else {
                panic!("expected draw");
            };
            d.adjust_stroke_width(w);
            assert!(
                session
                    .exec(SetDraw {
                        id,
                        draw: d,
                        coalesce: true,
                    })
                    .is_done()
            );
        }
        assert_eq!(session.history().len(), before_len + 1);
        assert!(session.undo());
        let Payload::Draw(undone) = session.document().object_payload(id).unwrap() else {
            panic!("expected draw");
        };
        assert!((undone.default_width - 4.0).abs() < 1e-4);
    }
}
