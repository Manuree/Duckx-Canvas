//! `flow.add`, `flow.set`, and `flow.set_end` — flow connector edits.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Flow, FlowEnd, FlowSide, Payload};
use crate::math::Transform2D;
use crate::ops::history::ObjectDelta;
use crate::ops::{AddObject, CommittedEdit, NewObject, OneShot, OpReject, OpResult};
use crate::session::Session;

fn targets_valid(document: &Document, flow: &Flow) -> bool {
    flow.targets().all(|target| document.is_flow_target(target))
}

/// Inserts a flow connector at the root, selects it, and records one undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct AddFlow {
    pub name: String,
    pub flow: Flow,
}

impl OneShot for AddFlow {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        targets_valid(document, &self.flow)
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        session.exec(AddObject {
            name: self.name,
            object: NewObject::Flow(self.flow),
            transform: Transform2D::IDENTITY,
            parent: None,
        })
    }
}

/// Writes `flow` onto flow object `id`. Consecutive edits of one flow coalesce
/// when `coalesce` is set.
#[derive(Clone, Debug, PartialEq)]
pub struct SetFlow {
    pub id: ObjectId,
    pub flow: Flow,
    pub coalesce: bool,
}

impl OneShot for SetFlow {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload_ref(self.id), Some(Payload::Flow(_)))
            && targets_valid(document, &self.flow)
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        if !self.poll(&session.document, &session.context) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::Flow(self.flow);
        if after == before {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::Flow, self.id)
            && session
                .history
                .amend_single_payload(CommittedEdit::Flow, self.id, after.clone())
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Flow,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::Flow, self.id, self.coalesce);
        OpResult::Done(())
    }
}

/// Replaces one end of flow object `id` in one undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct SetFlowEnd {
    pub id: ObjectId,
    pub side: FlowSide,
    pub end: FlowEnd,
}

impl SetFlowEnd {
    fn next(&self, document: &Document) -> Option<Flow> {
        let Some(Payload::Flow(flow)) = document.object_payload_ref(self.id) else {
            return None;
        };
        let mut next = flow.clone();
        *next.end_mut(self.side) = self.end.clone();
        targets_valid(document, &next).then_some(next)
    }
}

impl OneShot for SetFlowEnd {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.next(document).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(flow) = self.next(&session.document) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        SetFlow {
            id: self.id,
            flow,
            coalesce: false,
        }
        .execute(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{FlowAnchor, Group};
    use crate::math::Vec2;
    use crate::ops::{DeleteObjectIds, DuplicateObjectIds, NudgeObjectIds};

    fn session() -> Session {
        Session::new(Vec2::new(800.0, 600.0))
    }

    fn add_box(session: &mut Session, x: f32, y: f32) -> ObjectId {
        let OpResult::Done(id) = session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Group(Group::new(100.0, 60.0)),
            transform: Transform2D {
                translation: Vec2::new(x, y),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add box");
        };
        id
    }

    fn attached(target: ObjectId) -> FlowEnd {
        FlowEnd::attached(target, FlowAnchor::Four(None))
    }

    fn flow_of(session: &Session, id: ObjectId) -> Flow {
        let Some(Payload::Flow(flow)) = session.document().object_payload(id) else {
            panic!("expected flow");
        };
        flow
    }

    #[test]
    fn add_rejects_missing_targets_and_flow_targets() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let OpResult::Done(f) = s.exec(AddFlow {
            name: "f".into(),
            flow: Flow::new(attached(a), FlowEnd::Canvas(Vec2::new(300.0, 0.0))),
        }) else {
            panic!("add flow");
        };
        assert_eq!(s.history().last_edit(), Some(CommittedEdit::ObjectAdd));
        assert!(
            !s.exec(AddFlow {
                name: "g".into(),
                flow: Flow::new(attached(f), attached(a)),
            })
            .is_done()
        );
    }

    #[test]
    fn deleting_a_target_detaches_in_place_and_undo_reattaches() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let b = add_box(&mut s, 400.0, 0.0);
        let OpResult::Done(f) = s.exec(AddFlow {
            name: "f".into(),
            flow: Flow::new(attached(a), attached(b)),
        }) else {
            panic!("add flow");
        };
        let before = s.document().resolve_flow(f).unwrap();

        assert!(s.exec(DeleteObjectIds { ids: vec![b] }).is_done());
        let detached = flow_of(&s, f);
        assert!(detached.start.target() == Some(a));
        let FlowEnd::Canvas(p) = detached.end else {
            panic!("end should detach");
        };
        assert!((p.x - before.end.point.x).abs() < 1e-3);
        assert!((p.y - before.end.point.y).abs() < 1e-3);

        assert!(s.undo());
        assert_eq!(flow_of(&s, f).end.target(), Some(b));
        assert!(s.redo());
        assert!(matches!(flow_of(&s, f).end, FlowEnd::Canvas(_)));
        assert!(s.undo());
        assert_eq!(flow_of(&s, f).end.target(), Some(b));
    }

    #[test]
    fn deleting_flow_and_target_together_restores_both() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let b = add_box(&mut s, 400.0, 0.0);
        let OpResult::Done(f) = s.exec(AddFlow {
            name: "f".into(),
            flow: Flow::new(attached(a), attached(b)),
        }) else {
            panic!("add flow");
        };
        assert!(s.exec(DeleteObjectIds { ids: vec![b, f] }).is_done());
        assert!(s.document().object(f).is_none());
        assert!(s.undo());
        assert_eq!(flow_of(&s, f).end.target(), Some(b));
    }

    #[test]
    fn duplicating_both_targets_brings_the_flow_along() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let b = add_box(&mut s, 400.0, 0.0);
        let OpResult::Done(f) = s.exec(AddFlow {
            name: "f".into(),
            flow: Flow::new(attached(a), attached(b)),
        }) else {
            panic!("add flow");
        };
        let OpResult::Done(clones) = s.exec(DuplicateObjectIds {
            ids: vec![a, b],
            offset: Vec2::new(0.0, 200.0),
        }) else {
            panic!("duplicate");
        };
        assert_eq!(clones.len(), 3);
        let flow_clone = clones
            .iter()
            .copied()
            .find(|&id| {
                id != f && matches!(s.document().object_payload_ref(id), Some(Payload::Flow(_)))
            })
            .expect("flow clone");
        let cloned = flow_of(&s, flow_clone);
        assert!(clones.contains(&cloned.start.target().unwrap()));
        assert!(clones.contains(&cloned.end.target().unwrap()));
        assert_eq!(flow_of(&s, f).start.target(), Some(a));
    }

    #[test]
    fn duplicating_only_the_flow_keeps_its_targets() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let b = add_box(&mut s, 400.0, 0.0);
        let OpResult::Done(f) = s.exec(AddFlow {
            name: "f".into(),
            flow: Flow::new(attached(a), attached(b)),
        }) else {
            panic!("add flow");
        };
        let OpResult::Done(clones) = s.exec(DuplicateObjectIds::with_default_offset(vec![f]))
        else {
            panic!("duplicate");
        };
        assert_eq!(clones.len(), 1);
        let cloned = flow_of(&s, clones[0]);
        assert_eq!(cloned.start.target(), Some(a));
        assert_eq!(cloned.end.target(), Some(b));
    }

    #[test]
    fn moving_a_flow_moves_only_its_canvas_ends() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let OpResult::Done(f) = s.exec(AddFlow {
            name: "f".into(),
            flow: Flow::new(attached(a), FlowEnd::Canvas(Vec2::new(400.0, 30.0))),
        }) else {
            panic!("add flow");
        };
        let before = s.document().resolve_flow(f).unwrap();
        assert!(
            s.exec(NudgeObjectIds {
                ids: vec![f],
                delta: Vec2::new(0.0, 10.0),
            })
            .is_done()
        );
        let after = s.document().resolve_flow(f).unwrap();
        assert_eq!(after.start.point, before.start.point);
        assert!((after.end.point.y - before.end.point.y - 10.0).abs() < 1e-3);

        assert!(s.exec(DeleteObjectIds { ids: vec![a] }).is_done());
        let detached = s.document().resolve_flow(f).unwrap();
        assert!((detached.start.point.x - after.start.point.x).abs() < 1e-3);
        assert!((detached.start.point.y - after.start.point.y).abs() < 1e-3);
    }

    fn pointed_flow(a: ObjectId, b: ObjectId) -> Flow {
        let mut flow = Flow::new(
            FlowEnd::attached(a, FlowAnchor::Eight(Some(crate::data::Compass8::NE))),
            FlowEnd::Object {
                target: b,
                anchor: FlowAnchor::free(0.0, 0.3),
                pointer: Some(
                    crate::data::FlowPointer::new(0.25, 0.75).with_note(Some("Submit".into())),
                ),
            },
        );
        flow.set_label(Some("calls"));
        flow.stroke_dashed = true;
        flow
    }

    #[test]
    fn packages_round_trip_flows_by_key() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let b = add_box(&mut s, 400.0, 0.0);
        let OpResult::Done(f) = s.exec(AddFlow {
            name: "f".into(),
            flow: pointed_flow(a, b),
        }) else {
            panic!("add flow");
        };
        let bytes = crate::save_duckx(s.document()).unwrap();
        let loaded = crate::load_duckx(&bytes).unwrap();
        let key = |doc: &Document, id| doc.object(id).unwrap().key().to_string();
        let lf = loaded.object_by_key(&key(s.document(), f)).unwrap();
        let la = loaded.object_by_key(&key(s.document(), a)).unwrap();
        let lb = loaded.object_by_key(&key(s.document(), b)).unwrap();
        let Some(Payload::Flow(flow)) = loaded.object_payload(lf) else {
            panic!("expected flow");
        };
        let mut expected = pointed_flow(la, lb);
        expected.stroke_dashed = true;
        assert_eq!(flow, expected);
        assert_eq!(
            loaded.resolve_flow(lf).unwrap(),
            s.document().resolve_flow(f).unwrap()
        );
    }

    #[test]
    fn packages_store_direction_and_label_at_top_level_of_flow_data() {
        use std::io::Read as _;
        use crate::data::FlowDirection;

        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let b = add_box(&mut s, 400.0, 0.0);

        let mut ids = Vec::new();
        for dir in [
            FlowDirection::Forward,
            FlowDirection::Backward,
            FlowDirection::Both,
            FlowDirection::None,
        ] {
            let mut flow = pointed_flow(a, b);
            flow.set_direction(dir);
            flow.set_label(Some(dir.as_str()));
            let OpResult::Done(id) = s.exec(AddFlow {
                name: format!("flow_{}", dir.as_str()),
                flow,
            }) else {
                panic!("add flow");
            };
            ids.push((id, dir));
        }

        let bytes = crate::save_duckx(s.document()).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let mut saw_flow_json = 0usize;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).unwrap();
            let name = file.name().unwrap();
            if !name.starts_with("objects/flow_") || !name.ends_with(".json") {
                continue;
            }
            let mut buf = String::new();
            file.read_to_string(&mut buf).unwrap();
            let obj: serde_json::Value = serde_json::from_str(&buf).unwrap();
            let data = &obj["data"];
            assert!(data.get("direction").and_then(|v| v.as_str()).is_some());
            assert_eq!(data["label"], data["direction"]);
            assert!(data["style"].get("arrow_start").is_none());
            assert!(data["style"].get("arrow_end").is_none());
            assert!(data["style"].get("label").is_none());
            saw_flow_json += 1;
        }
        assert_eq!(saw_flow_json, 4);

        let loaded = crate::load_duckx(&bytes).unwrap();
        for (id, expected_dir) in ids {
            let key = s.document().object(id).unwrap().key();
            let loaded_id = loaded.object_by_key(key).unwrap();
            let Some(Payload::Flow(flow)) = loaded.object_payload(loaded_id) else {
                panic!("expected flow");
            };
            assert_eq!(flow.direction(), expected_dir);
            assert_eq!(flow.label.as_deref(), Some(expected_dir.as_str()));
        }
    }

    #[test]
    fn copy_paste_brings_flows_between_copied_targets() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let b = add_box(&mut s, 400.0, 0.0);
        let OpResult::Done(_) = s.exec(AddFlow {
            name: "f".into(),
            flow: pointed_flow(a, b),
        }) else {
            panic!("add flow");
        };
        let bundle = crate::clipboard::ClipboardBundle::capture(s.document(), &[a, b]).unwrap();
        assert_eq!(bundle.objects.len(), 3);
        let decoded =
            crate::clipboard::ClipboardBundle::decode_package(&bundle.encode_package().unwrap())
                .unwrap();
        let OpResult::Done(pasted) = s.exec(crate::ops::PasteObjects {
            bundle: decoded,
            anchor_center: Vec2::new(200.0, 400.0),
        }) else {
            panic!("paste");
        };
        let flow = pasted
            .iter()
            .find_map(|&id| match s.document().object_payload(id) {
                Some(Payload::Flow(flow)) => Some(flow),
                _ => None,
            })
            .expect("pasted flow");
        assert!(pasted.contains(&flow.start.target().unwrap()));
        assert!(pasted.contains(&flow.end.target().unwrap()));

        let only_flow = crate::clipboard::ClipboardBundle::capture(s.document(), &[pasted[2]]);
        let Payload::Flow(loose) = &only_flow.unwrap().objects[0].payload else {
            panic!("expected flow");
        };
        assert!(matches!(loose.start, FlowEnd::Canvas(_)));
        assert!(matches!(loose.end, FlowEnd::Canvas(_)));
    }

    #[test]
    fn headless_json_patches_ends_and_style() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let b = add_box(&mut s, 400.0, 0.0);
        let doc = s.document();
        let key_b = doc.object(b).unwrap().key().to_string();
        let flow = Payload::Flow(Flow::new(
            attached(a),
            FlowEnd::Canvas(Vec2::new(10.0, 10.0)),
        ));
        let patched = crate::patch_existing_payload(
            &flow,
            serde_json::json!({
                "end": {"target": key_b, "anchor": "w", "pointer": {"u": 0.5, "v": 0.5, "note": "logo"}},
                "direction": "both",
                "label": "uses",
                "style": {"stroke_width": 3.0}
            }),
            doc,
        )
        .unwrap();
        let Payload::Flow(patched) = patched else {
            panic!("expected flow");
        };
        assert_eq!(patched.start.target(), Some(a));
        assert_eq!(patched.end.target(), Some(b));
        assert_eq!(
            patched.end.anchor(),
            Some(FlowAnchor::Four(Some(crate::data::Compass4::W)))
        );
        assert_eq!(patched.direction(), crate::data::FlowDirection::Both);
        assert!(patched.arrow_start && patched.arrow_end);
        assert_eq!(patched.label.as_deref(), Some("uses"));
        assert!((patched.stroke_width - 3.0).abs() < 1e-6);

        let back = crate::patch_existing_payload(
            &Payload::Flow(patched),
            serde_json::json!({"end": {"point": [5.0, 6.0]}, "direction": "none", "label": null}),
            doc,
        )
        .unwrap();
        let Payload::Flow(back) = back else {
            panic!("expected flow");
        };
        assert_eq!(back.end, FlowEnd::Canvas(Vec2::new(5.0, 6.0)));
        assert_eq!(back.direction(), crate::data::FlowDirection::None);
        assert!(!back.arrow_start && !back.arrow_end);
        assert_eq!(back.label, None);
        assert!(
            crate::payload_from_kind_and_json(
                "flow",
                serde_json::json!({"start": {"target": "missing"}}),
                doc
            )
            .is_err()
        );
    }

    #[test]
    fn set_flow_end_retargets_in_one_step() {
        let mut s = session();
        let a = add_box(&mut s, 0.0, 0.0);
        let b = add_box(&mut s, 400.0, 0.0);
        let OpResult::Done(f) = s.exec(AddFlow {
            name: "f".into(),
            flow: Flow::new(attached(a), FlowEnd::Canvas(Vec2::new(300.0, 300.0))),
        }) else {
            panic!("add flow");
        };
        let len = s.history().len();
        assert!(
            s.exec(SetFlowEnd {
                id: f,
                side: FlowSide::End,
                end: attached(b),
            })
            .is_done()
        );
        assert_eq!(s.history().len(), len + 1);
        assert_eq!(flow_of(&s, f).end.target(), Some(b));
        assert!(
            !s.exec(SetFlowEnd {
                id: f,
                side: FlowSide::End,
                end: attached(f),
            })
            .is_done()
        );
        assert!(s.undo());
        assert!(matches!(flow_of(&s, f).end, FlowEnd::Canvas(_)));
    }
}
