//! `style.apply` — replace payloads for one or more objects in a single undo step.

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Applies updated payloads to a batch of objects as one [`CommittedEdit::Style`] undo step.
///
/// `transforms` carries box moves that keep world position when a payload edit
/// changes its local origin (draw stroke-width normalization). When `coalesce`
/// is set, a later batch with the same payload ids amends this step.
#[derive(Clone, Debug, PartialEq)]
pub struct ApplyPayloads {
    pub updates: Vec<(ObjectId, Payload)>,
    pub transforms: Vec<(ObjectId, crate::math::Transform2D)>,
    pub coalesce: bool,
}

fn valid_payload_for(document: &Document, existing: &Payload, next: &Payload) -> bool {
    match (existing, next) {
        (Payload::Path(_), Payload::Path(path)) => path.is_valid(),
        (Payload::Text(_), Payload::Text(_)) => true,
        (Payload::CodeBlock(_), Payload::CodeBlock(_)) => true,
        (Payload::Markdown(_), Payload::Markdown(_)) => true,
        (Payload::Bookmark(_), Payload::Bookmark(_)) => true,
        (Payload::PluginObject(_), Payload::PluginObject(_)) => true,
        (Payload::TodoList(_), Payload::TodoList(_)) => true,
        (Payload::ScheduledTasks(_), Payload::ScheduledTasks(_)) => true,
        (Payload::CopyFiles(_), Payload::CopyFiles(_)) => true,
        (Payload::AsciiArtboard(_), Payload::AsciiArtboard(_)) => true,
        (Payload::ComicGrid(_), Payload::ComicGrid(_)) => true,
        (Payload::Image(_), Payload::Image(_)) => true,
        (Payload::AnimatedImage(_), Payload::AnimatedImage(_)) => true,
        (Payload::Svg(_), Payload::Svg(_)) => true,
        (Payload::Draw(_), Payload::Draw(draw)) => {
            !draw.strokes.is_empty() && draw.strokes.iter().all(|s| !s.points.is_empty())
        }
        (Payload::Line(_), Payload::Line(_)) => true,
        (Payload::Frame(_), Payload::Frame(_)) => true,
        (Payload::Flow(_), Payload::Flow(flow)) => {
            flow.targets().all(|target| document.is_flow_target(target))
        }
        _ => false,
    }
}

impl OneShot for ApplyPayloads {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let payload_changed = self.updates.iter().any(|(id, next)| {
            document
                .object_payload(*id)
                .is_some_and(|before| valid_payload_for(document, &before, next) && &before != next)
        });
        let transform_changed = self.transforms.iter().any(|(id, next)| {
            document
                .object(*id)
                .is_some_and(|object| object.transform() != *next)
        });
        payload_changed || transform_changed
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let ids: Vec<ObjectId> = self.updates.iter().map(|(id, _)| *id).collect();
        if self.coalesce
            && session.matches_multi_burst(CommittedEdit::Style, &ids)
            && let Some(previous) = session.history.amend_style(&self.updates, &self.transforms)
        {
            for (_, after) in &self.updates {
                session.document.retain_payload(after);
            }
            for (id, after) in &self.updates {
                let _ = session.document.replace_payload(*id, after.clone());
            }
            for (id, transform) in &self.transforms {
                let _ = session.document.set_transform(*id, *transform);
            }
            for old in &previous {
                session.document.release_payload(old);
            }
            return OpResult::Done(self.updates.len().max(self.transforms.len()));
        }

        let mut seen = HashSet::with_capacity(self.updates.len());
        let mut deltas = Vec::with_capacity(self.updates.len() + self.transforms.len());
        let mut committed_ids = Vec::with_capacity(self.updates.len());
        for (id, after) in &self.updates {
            if !seen.insert(*id) {
                continue;
            }
            let Some(before) = session.document.object_payload(*id) else {
                continue;
            };
            if !valid_payload_for(&session.document, &before, after) || before == *after {
                continue;
            }
            session.document.retain_payload(&before);
            if !session.document.replace_payload(*id, after.clone()) {
                session.document.release_payload(&before);
                continue;
            }
            session.document.retain_payload(after);
            committed_ids.push(*id);
            deltas.push(ObjectDelta::Payload {
                id: *id,
                before,
                after: after.clone(),
            });
        }
        for (id, transform) in &self.transforms {
            let Some(before) = session
                .document
                .object(*id)
                .map(|object| object.transform())
            else {
                continue;
            };
            if before == *transform {
                continue;
            }
            if session.document.set_transform(*id, *transform) {
                deltas.push(ObjectDelta::Transform {
                    id: *id,
                    before,
                    after: *transform,
                });
            }
        }
        let count = deltas.len();
        if count == 0 {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit_held(CommittedEdit::Style, deltas);
        session.set_multi_burst(CommittedEdit::Style, committed_ids, self.coalesce);
        OpResult::Done(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Rgba, Text, VectorPath};
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn apply_payloads_batches_multiple_objects_into_one_undo_step() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "Rect".into(),
            object: NewObject::Path(VectorPath::rectangle(80.0, 60.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "Text".into(),
            object: NewObject::Text(Text::new("Hello")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text");
        };

        let before_history = session.history().len();
        let red = Rgba::new(1.0, 0.0, 0.0, 1.0);
        let Payload::Path(mut next_path) = session.document().object_payload(rect_id).unwrap()
        else {
            panic!("rect payload");
        };
        next_path.fill = Some(crate::Paint::Solid(red));
        let Payload::Text(mut next_text) = session.document().object_payload(text_id).unwrap()
        else {
            panic!("text payload");
        };
        next_text.fill = red;

        let res = session.exec(ApplyPayloads {
            updates: vec![
                (rect_id, Payload::Path(next_path)),
                (text_id, Payload::Text(next_text)),
            ],
            transforms: Vec::new(),
            coalesce: false,
        });
        assert_eq!(res, OpResult::Done(2));
        assert_eq!(session.history().len(), before_history + 1);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Style));

        assert!(session.undo());
        let Payload::Path(undone_path) = session.document().object_payload(rect_id).unwrap() else {
            panic!("rect payload");
        };
        let Payload::Text(undone_text) = session.document().object_payload(text_id).unwrap() else {
            panic!("text payload");
        };
        assert_eq!(undone_path.fill, None);
        assert_eq!(undone_text.fill, Rgba::TRANSPARENT);

        assert!(session.redo());
        let Payload::Path(redone_path) = session.document().object_payload(rect_id).unwrap() else {
            panic!("rect payload");
        };
        let Payload::Text(redone_text) = session.document().object_payload(text_id).unwrap() else {
            panic!("text payload");
        };
        assert_eq!(redone_path.fill, Some(crate::Paint::Solid(red)));
        assert_eq!(redone_text.fill, red);
    }

    #[test]
    fn apply_payloads_rejects_noop_without_pushing_history() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "Rect".into(),
            object: NewObject::Path(VectorPath::rectangle(80.0, 60.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };
        let current = session.document().object_payload(rect_id).unwrap();
        let before_history = session.history().len();

        let res = session.exec(ApplyPayloads {
            updates: vec![(rect_id, current)],
            transforms: Vec::new(),
            coalesce: false,
        });
        assert_eq!(res, OpResult::Rejected(OpReject::PollFailed));
        assert_eq!(session.history().len(), before_history);
    }

    #[test]
    fn apply_payloads_coalesces_repeated_edits_of_the_same_objects() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut ids = Vec::new();
        for name in ["A", "B"] {
            let OpResult::Done(id) = session.exec(AddObject {
                name: name.into(),
                object: NewObject::Text(Text::new(name)),
                transform: Transform2D::IDENTITY,
                parent: None,
            }) else {
                panic!("add text");
            };
            ids.push(id);
        }
        let before_history = session.history().len();
        for color in [Rgba::new(1.0, 0.0, 0.0, 1.0), Rgba::new(0.0, 1.0, 0.0, 1.0)] {
            let mut updates = Vec::new();
            for id in &ids {
                let Payload::Text(mut text) = session.document().object_payload(*id).unwrap()
                else {
                    panic!("text payload");
                };
                text.fill = color;
                updates.push((*id, Payload::Text(text)));
            }
            let res = session.exec(ApplyPayloads {
                updates,
                transforms: Vec::new(),
                coalesce: true,
            });
            assert!(res.is_done());
        }
        assert_eq!(session.history().len(), before_history + 1);
        assert!(session.undo());
        for id in &ids {
            let Payload::Text(text) = session.document().object_payload(*id).unwrap() else {
                panic!("text payload");
            };
            assert_eq!(text.fill, Rgba::TRANSPARENT);
        }
    }

    #[test]
    fn svg_add_dedup_apply_payloads_and_undo_redo() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let svg_bytes = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24"/></svg>"#;
        let red = Rgba::new(1.0, 0.0, 0.0, 1.0);
        let blue = Rgba::new(0.0, 0.0, 1.0, 1.0);

        let OpResult::Done(id1) = session.exec(AddObject {
            name: "icon-1".into(),
            object: NewObject::Svg {
                width: 80.0,
                height: 80.0,
                color: red,
                preserve_colors: true,
                bytes: svg_bytes.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add svg 1");
        };
        let OpResult::Done(id2) = session.exec(AddObject {
            name: "icon-2".into(),
            object: NewObject::Svg {
                width: 80.0,
                height: 80.0,
                color: red,
                preserve_colors: true,
                bytes: svg_bytes.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add svg 2");
        };

        let Payload::Svg(s1) = session.document().object_payload(id1).unwrap() else {
            panic!("expected svg");
        };
        let Payload::Svg(s2) = session.document().object_payload(id2).unwrap() else {
            panic!("expected svg");
        };
        assert_eq!(s1.asset, s2.asset);
        assert_eq!(session.document().asset_count(), 1);
        assert!(session.document().asset_refs(s1.asset) >= 2);

        let mut next = s1;
        next.color = blue;
        next.preserve_colors = false;
        assert!(
            session
                .exec(ApplyPayloads {
                    updates: vec![(id1, Payload::Svg(next))],
                    transforms: Vec::new(),
                    coalesce: false,
                })
                .is_done()
        );
        let Payload::Svg(updated) = session.document().object_payload(id1).unwrap() else {
            panic!("expected svg");
        };
        assert!(!updated.preserve_colors);
        assert_eq!(updated.color, blue);

        assert!(session.undo());
        let Payload::Svg(reverted) = session.document().object_payload(id1).unwrap() else {
            panic!("expected svg");
        };
        assert!(reverted.preserve_colors);
        assert_eq!(reverted.color, red);

        assert!(session.redo());
        let Payload::Svg(redone) = session.document().object_payload(id1).unwrap() else {
            panic!("expected svg");
        };
        assert!(!redone.preserve_colors);
        assert_eq!(redone.color, blue);
    }

    #[test]
    fn apply_payloads_updates_flows_in_one_step_and_rejects_invalid_targets() {
        use crate::data::{Flow, FlowAnchor, FlowAnchorMode, FlowEnd};
        use crate::ops::AddFlow;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(box_a) = session.exec(AddObject {
            name: "A".into(),
            object: NewObject::Path(VectorPath::rectangle(80.0, 60.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add A");
        };
        let OpResult::Done(box_b) = session.exec(AddObject {
            name: "B".into(),
            object: NewObject::Path(VectorPath::rectangle(80.0, 60.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(240.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add B");
        };
        let OpResult::Done(f1) = session.exec(AddFlow {
            name: "Flow 1".into(),
            flow: Flow::new(
                FlowEnd::attached(box_a, FlowAnchor::Four(None)),
                FlowEnd::attached(box_b, FlowAnchor::Four(None)),
            ),
        }) else {
            panic!("add f1");
        };
        let OpResult::Done(f2) = session.exec(AddFlow {
            name: "Flow 2".into(),
            flow: Flow::new(
                FlowEnd::Canvas(Vec2::new(0.0, 200.0)),
                FlowEnd::Canvas(Vec2::new(200.0, 200.0)),
            ),
        }) else {
            panic!("add f2");
        };

        let mut next1 = match session.document().object_payload(f1).unwrap() {
            Payload::Flow(f) => f,
            _ => unreachable!(),
        };
        next1.stroke = Rgba::new(1.0, 0.2, 0.2, 1.0);
        next1.set_stroke_width(5.0);
        next1.arrow_start = true;
        next1.set_anchor_mode(FlowAnchorMode::Eight, None);
        next1.set_label(Some("calls"));

        let mut next2 = match session.document().object_payload(f2).unwrap() {
            Payload::Flow(f) => f,
            _ => unreachable!(),
        };
        next2.stroke = Rgba::new(1.0, 0.2, 0.2, 1.0);
        next2.set_stroke_width(5.0);

        assert_eq!(
            session.exec(ApplyPayloads {
                updates: vec![(f1, Payload::Flow(next1.clone())), (f2, Payload::Flow(next2))],
                transforms: Vec::new(),
                coalesce: false,
            }),
            OpResult::Done(2)
        );
        let Payload::Flow(updated1) = session.document().object_payload(f1).unwrap() else {
            panic!("expected flow");
        };
        assert_eq!(updated1.stroke_width, 5.0);
        assert!(updated1.arrow_start);
        assert_eq!(updated1.start.anchor(), Some(FlowAnchor::Eight(None)));
        assert_eq!(updated1.label.as_deref(), Some("calls"));

        let mut invalid = updated1.clone();
        invalid.end = FlowEnd::attached(f2, FlowAnchor::Four(None));
        assert!(
            !session
                .exec(ApplyPayloads {
                    updates: vec![(f1, Payload::Flow(invalid))],
                    transforms: Vec::new(),
                    coalesce: false,
                })
                .is_done()
        );

        assert!(session.undo());
        let Payload::Flow(reverted1) = session.document().object_payload(f1).unwrap() else {
            panic!("expected flow");
        };
        assert_eq!(reverted1.stroke_width, Flow::DEFAULT_STROKE_WIDTH);
        assert!(!reverted1.arrow_start);
        assert_eq!(reverted1.start.anchor(), Some(FlowAnchor::Four(None)));
        assert_eq!(reverted1.label, None);

        assert!(session.redo());
        let Payload::Flow(redone1) = session.document().object_payload(f1).unwrap() else {
            panic!("expected flow");
        };
        assert_eq!(redone1, updated1);
    }
}
