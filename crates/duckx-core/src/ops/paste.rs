//! `object.paste` — inserts a [`ClipboardBundle`] centered at a world anchor in one undo step.

use crate::ObjectId;
use crate::clipboard::ClipboardBundle;
use crate::context::Context;
use crate::data::Document;
use crate::math::Vec2;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Pastes `bundle` centered around `anchor_center` as a single undo step and selects the pasted objects.
#[derive(Clone, Debug, PartialEq)]
pub struct PasteObjects {
    pub bundle: ClipboardBundle,
    pub anchor_center: Vec2,
}

impl OneShot for PasteObjects {
    type Output = Vec<ObjectId>;

    fn poll(&self, _document: &Document, _context: &Context) -> bool {
        !self.bundle.objects.is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let mut bundle = self.bundle;
        // A pasted frame is an independent copy: fresh key (set by insert) and
        // no link back to the package it came from.
        for obj in &mut bundle.objects {
            if let crate::data::Payload::Frame(frame) = &mut obj.payload {
                frame.source = None;
            }
        }
        let bundle_center = Vec2::new(
            bundle.bounds_min.x + bundle.bounds_size.x * 0.5,
            bundle.bounds_min.y + bundle.bounds_size.y * 0.5,
        );
        let shift = Vec2::new(
            self.anchor_center.x - bundle_center.x,
            self.anchor_center.y - bundle_center.y,
        );

        for (_, bytes) in &bundle.assets {
            session.document.stage_asset(bytes);
        }

        let target_parent = session.isolated_group().filter(|&gid| {
            crate::data::is_group(&session.document, gid)
                || crate::data::is_node_group(&session.document, gid)
        });

        let mut inserted_ids: Vec<ObjectId> = Vec::with_capacity(bundle.objects.len());
        for obj in &bundle.objects {
            let mut transform = obj.transform;
            transform.translation.x += shift.x;
            transform.translation.y += shift.y;
            let parent = if obj.parent.is_none()
                && !matches!(
                    obj.payload,
                    crate::data::Payload::Flow(_) | crate::data::Payload::Frame(_)
                ) {
                target_parent
            } else {
                None
            };
            match session.document.insert_cloned_with_payload(
                obj.name.clone(),
                obj.payload.clone(),
                transform,
                parent,
            ) {
                Ok(id) => inserted_ids.push(id),
                Err(err) => {
                    for id in inserted_ids {
                        session.document.remove_object(id);
                    }
                    return OpResult::Rejected(OpReject::Document(err));
                }
            }
        }

        for (idx, obj) in bundle.objects.iter().enumerate() {
            if let crate::data::Payload::Flow(flow) = &obj.payload {
                let mut flow = flow.clone();
                flow.remap_targets(None, Vec2::ZERO, |target| {
                    crate::clipboard::bundle_index(target)
                        .and_then(|i| inserted_ids.get(i).copied())
                });
                session
                    .document
                    .replace_payload(inserted_ids[idx], crate::data::Payload::Flow(flow));
            }
        }

        // Apply remapped internal parents in a second pass (parent may follow child in z-order).
        for (idx, obj) in bundle.objects.iter().enumerate() {
            if let Some(parent_idx) = obj.parent
                && let (Some(&child_id), Some(&parent_id)) =
                    (inserted_ids.get(idx), inserted_ids.get(parent_idx))
            {
                let _ = session.document.set_parent(child_id, Some(parent_id));
            }
        }

        let mut deltas: Vec<ObjectDelta> = inserted_ids
            .iter()
            .filter_map(|&id| {
                let state = session.document.snapshot(id)?;
                Some(ObjectDelta::Add { id, state })
            })
            .collect();

        for conn in &bundle.connections {
            let (Some(&from_object), Some(&to_object)) = (
                inserted_ids.get(conn.from_object),
                inserted_ids.get(conn.to_object),
            ) else {
                continue;
            };
            if let Ok(conn_id) =
                session
                    .document
                    .connect(from_object, conn.from_socket, to_object, conn.to_socket)
                && let Some(connection) = session.document.connection(conn_id)
            {
                deltas.push(ObjectDelta::Connect {
                    id: conn_id,
                    connection,
                });
            }
        }

        let selected = crate::data::promote_in_scope(
            &session.document,
            inserted_ids.iter().copied(),
            session.isolated_group(),
        );
        if selected.is_empty() {
            session.select_set(inserted_ids.iter().copied());
        } else {
            session.select_set(selected);
        }
        session.commit(CommittedEdit::ObjectPaste, deltas);
        OpResult::Done(inserted_ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{SocketKey, Text, VectorPath};
    use crate::math::Transform2D;
    use crate::ops::{AddObject, ConnectSockets, NewObject};

    #[test]
    fn paste_across_independent_sessions_preserves_assets_connections_and_undo() {
        let mut src = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(parent) = src.exec(AddObject {
            name: "ParentRect".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 60.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(10.0, 20.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add parent");
        };
        let OpResult::Done(img_a) = src.exec(AddObject {
            name: "ImgA".into(),
            object: NewObject::Image {
                width: 40.0,
                height: 40.0,
                bytes: b"cross-window-img-a".to_vec(),
            },
            transform: Transform2D {
                translation: Vec2::new(20.0, 30.0),
                ..Transform2D::IDENTITY
            },
            parent: Some(parent),
        }) else {
            panic!("add img_a");
        };
        let OpResult::Done(out_node) = src.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Node(crate::data::NodePayload::new(
                crate::data::NodeKind::ImageOutput,
            )),
            transform: Transform2D {
                translation: Vec2::new(150.0, 20.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add out_node");
        };
        assert!(
            src.exec(ConnectSockets {
                from_object: img_a,
                from_socket: SocketKey::IMAGE,
                to_object: out_node,
                to_socket: SocketKey::IMAGE,
            })
            .is_done()
        );
        let OpResult::Done(note) = src.exec(AddObject {
            name: "Note".into(),
            object: NewObject::Text(Text::new("Hi")),
            transform: Transform2D {
                translation: Vec2::new(30.0, 40.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add note");
        };

        // Simulates duck(a) encoding to OS clipboard, duck(b) decoding and pasting.
        let bundle =
            ClipboardBundle::capture(src.document(), &[parent, img_a, out_node, note]).unwrap();
        let pkg_bytes = bundle.encode_package().unwrap();
        let decoded = ClipboardBundle::decode_package(&pkg_bytes).unwrap();

        let mut dst = Session::new(Vec2::new(800.0, 600.0));
        let anchor = Vec2::new(500.0, 400.0);
        let OpResult::Done(pasted) = dst.exec(PasteObjects {
            bundle: decoded,
            anchor_center: anchor,
        }) else {
            panic!("paste failed");
        };
        assert_eq!(pasted.len(), 4);
        assert_eq!(dst.document().object_count(), 4);
        assert_eq!(dst.document().asset_count(), 1);
        assert_eq!(dst.document().iter_connections().count(), 1);
        assert_eq!(
            dst.document().object(pasted[1]).unwrap().parent(),
            Some(pasted[0])
        );
        assert_eq!(dst.history().last_edit(), Some(CommittedEdit::ObjectPaste));

        // Combined pasted bounds center should land at `anchor`.
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &id in &pasted {
            let aabb = dst.document().world_aabb(id).unwrap();
            min_x = min_x.min(aabb.min.x);
            min_y = min_y.min(aabb.min.y);
            max_x = max_x.max(aabb.max.x);
            max_y = max_y.max(aabb.max.y);
        }
        assert!((((min_x + max_x) * 0.5) - anchor.x).abs() < 1e-2);
        assert!((((min_y + max_y) * 0.5) - anchor.y).abs() < 1e-2);

        assert!(dst.undo());
        assert_eq!(dst.document().object_count(), 0);
        assert_eq!(dst.document().iter_connections().count(), 0);
        assert!(dst.redo());
        assert_eq!(dst.document().object_count(), 4);
        assert_eq!(dst.document().iter_connections().count(), 1);
    }

    #[test]
    fn paste_in_place_into_isolated_canvas_group_and_clip_group() {
        use crate::data::{Group, Payload};
        use crate::ops::{GroupObjects, MakeClippingMask};

        for make_clip in [false, true] {
            let mut session = Session::new(Vec2::new(800.0, 600.0));
            let OpResult::Done(mask) = session.exec(AddObject {
                name: "Mask".into(),
                object: NewObject::Path(VectorPath::rectangle(200.0, 150.0, 0.0)),
                transform: Transform2D {
                    translation: Vec2::new(10.0, 20.0),
                    ..Transform2D::IDENTITY
                },
                parent: None,
            }) else {
                panic!("add mask");
            };
            let OpResult::Done(item) = session.exec(AddObject {
                name: "Item".into(),
                object: NewObject::Image {
                    width: 60.0,
                    height: 40.0,
                    bytes: b"group-item".to_vec(),
                },
                transform: Transform2D {
                    translation: Vec2::new(30.0, 40.0),
                    ..Transform2D::IDENTITY
                },
                parent: None,
            }) else {
                panic!("add item");
            };
            let group_id = if make_clip {
                let OpResult::Done(gid) = session.exec(MakeClippingMask {
                    ids: vec![mask, item],
                }) else {
                    panic!("make clip group");
                };
                gid
            } else {
                let OpResult::Done(gid) = session.exec(GroupObjects {
                    ids: vec![mask, item],
                }) else {
                    panic!("make group");
                };
                gid
            };
            assert!(matches!(
                session.document().object_payload(group_id),
                Some(Payload::Group(Group { .. }))
            ));

            let OpResult::Done(source) = session.exec(AddObject {
                name: "Copied".into(),
                object: NewObject::Path(VectorPath::rectangle(30.0, 25.0, 0.0)),
                transform: Transform2D {
                    translation: Vec2::new(50.0, 60.0),
                    ..Transform2D::IDENTITY
                },
                parent: None,
            }) else {
                panic!("add source");
            };
            let bundle = ClipboardBundle::capture(session.document(), &[source]).unwrap();
            let orig_center = Vec2::new(
                bundle.bounds_min.x + bundle.bounds_size.x * 0.5,
                bundle.bounds_min.y + bundle.bounds_size.y * 0.5,
            );

            assert!(session.enter_group(group_id));
            let OpResult::Done(pasted) = session.exec(PasteObjects {
                bundle,
                anchor_center: orig_center,
            }) else {
                panic!("paste into group");
            };
            assert_eq!(pasted.len(), 1);
            let pasted_id = pasted[0];
            assert_eq!(
                session.document().object(pasted_id).unwrap().parent(),
                Some(group_id)
            );
            let t = session.document().object(pasted_id).unwrap().transform();
            assert!((t.translation.x - 50.0).abs() < 1e-3);
            assert!((t.translation.y - 60.0).abs() < 1e-3);
            assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![pasted_id]);

            assert!(session.undo());
            assert!(session.document().object(pasted_id).is_none());
            assert!(session.redo());
            assert_eq!(
                session.document().object(pasted_id).unwrap().parent(),
                Some(group_id)
            );
        }
    }

    #[test]
    fn paste_nested_subgroup_into_isolated_group_preserves_hierarchy_and_selection() {
        use crate::ops::GroupObjects;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(target_a) = session.exec(AddObject {
            name: "TA".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add target_a");
        };
        let OpResult::Done(target_b) = session.exec(AddObject {
            name: "TB".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(60.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add target_b");
        };
        let OpResult::Done(target_group) = session.exec(GroupObjects {
            ids: vec![target_a, target_b],
        }) else {
            panic!("group target");
        };

        let OpResult::Done(sub_a) = session.exec(AddObject {
            name: "SA".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 20.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(10.0, 10.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add sub_a");
        };
        let OpResult::Done(sub_b) = session.exec(AddObject {
            name: "SB".into(),
            object: NewObject::Text(Text::new("Sub")),
            transform: Transform2D {
                translation: Vec2::new(30.0, 10.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add sub_b");
        };
        let OpResult::Done(sub_group) = session.exec(GroupObjects {
            ids: vec![sub_a, sub_b],
        }) else {
            panic!("group sub");
        };

        let bundle =
            ClipboardBundle::capture(session.document(), &[sub_group, sub_a, sub_b]).unwrap();
        let orig_center = Vec2::new(
            bundle.bounds_min.x + bundle.bounds_size.x * 0.5,
            bundle.bounds_min.y + bundle.bounds_size.y * 0.5,
        );

        assert!(session.enter_group(target_group));
        let OpResult::Done(pasted) = session.exec(PasteObjects {
            bundle,
            anchor_center: orig_center,
        }) else {
            panic!("paste subgroup");
        };
        assert_eq!(pasted.len(), 3);
        let pasted_sub = pasted
            .iter()
            .copied()
            .find(|&id| crate::data::is_group(session.document(), id))
            .expect("pasted subgroup");
        assert_eq!(
            session.document().object(pasted_sub).unwrap().parent(),
            Some(target_group)
        );
        for &id in &pasted {
            if id != pasted_sub {
                assert_eq!(
                    session.document().object(id).unwrap().parent(),
                    Some(pasted_sub)
                );
            }
        }
        assert_eq!(
            session.selection().iter().collect::<Vec<_>>(),
            vec![pasted_sub]
        );
    }

    #[test]
    fn paste_flow_and_frame_stay_at_root_when_inside_isolated_group() {
        use crate::data::{Flow, FlowAnchor, FlowEnd, Frame};
        use crate::ops::{AddFlow, GroupObjects};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(g1) = session.exec(AddObject {
            name: "G1".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add g1");
        };
        let OpResult::Done(g2) = session.exec(AddObject {
            name: "G2".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(80.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add g2");
        };
        let OpResult::Done(group_id) = session.exec(GroupObjects { ids: vec![g1, g2] }) else {
            panic!("group");
        };

        let OpResult::Done(r1) = session.exec(AddObject {
            name: "R1".into(),
            object: NewObject::Path(VectorPath::rectangle(30.0, 30.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(10.0, 100.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add r1");
        };
        let OpResult::Done(r2) = session.exec(AddObject {
            name: "R2".into(),
            object: NewObject::Path(VectorPath::rectangle(30.0, 30.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(120.0, 100.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add r2");
        };
        let OpResult::Done(flow_id) = session.exec(AddFlow {
            name: "F".into(),
            flow: Flow::new(
                FlowEnd::attached(r1, FlowAnchor::free(0.0, 0.0)),
                FlowEnd::attached(r2, FlowAnchor::free(0.0, 0.0)),
            ),
        }) else {
            panic!("add flow");
        };
        let OpResult::Done(frame_id) = session.exec(AddObject {
            name: "Frame".into(),
            object: NewObject::Frame(Frame::new(200.0, 120.0)),
            transform: Transform2D {
                translation: Vec2::new(0.0, 80.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add frame");
        };

        let bundle =
            ClipboardBundle::capture(session.document(), &[r1, r2, flow_id, frame_id]).unwrap();
        let orig_center = Vec2::new(
            bundle.bounds_min.x + bundle.bounds_size.x * 0.5,
            bundle.bounds_min.y + bundle.bounds_size.y * 0.5,
        );

        assert!(session.enter_group(group_id));
        let OpResult::Done(pasted) = session.exec(PasteObjects {
            bundle,
            anchor_center: orig_center,
        }) else {
            panic!("paste");
        };
        assert_eq!(pasted.len(), 4);
        for &id in &pasted {
            let parent = session.document().object(id).unwrap().parent();
            match session.document().object_payload(id) {
                Some(crate::data::Payload::Flow(_)) | Some(crate::data::Payload::Frame(_)) => {
                    assert_eq!(parent, None);
                }
                _ => {
                    assert_eq!(parent, Some(group_id));
                }
            }
        }
    }

    #[test]
    fn paste_connected_nodes_into_isolated_node_group() {
        use crate::data::{NodeKind, NodeParams, NodePayload, Payload};
        use crate::ops::GroupNodes;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(n1) = session.exec(AddObject {
            name: "N1".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Value)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add n1");
        };
        let OpResult::Done(n2) = session.exec(AddObject {
            name: "N2".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Math)),
            transform: Transform2D {
                translation: Vec2::new(220.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add n2");
        };
        let OpResult::Done(node_group) = session.exec(GroupNodes { ids: vec![n1, n2] }) else {
            panic!("group nodes");
        };
        let ports_before = match session.document().object_payload(node_group) {
            Some(Payload::Node(n)) => match n.params {
                NodeParams::NodeGroup(data) => data.ports.len(),
                _ => panic!("expected NodeGroup"),
            },
            _ => panic!("expected Node"),
        };

        let OpResult::Done(src_a) = session.exec(AddObject {
            name: "SrcA".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Value)),
            transform: Transform2D {
                translation: Vec2::new(0.0, 200.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add src_a");
        };
        let OpResult::Done(src_b) = session.exec(AddObject {
            name: "SrcB".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Math)),
            transform: Transform2D {
                translation: Vec2::new(220.0, 200.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add src_b");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: src_a,
                    from_socket: SocketKey::VALUE,
                    to_object: src_b,
                    to_socket: SocketKey::A,
                })
                .is_done()
        );
        let bundle = ClipboardBundle::capture(session.document(), &[src_a, src_b]).unwrap();
        let orig_center = Vec2::new(
            bundle.bounds_min.x + bundle.bounds_size.x * 0.5,
            bundle.bounds_min.y + bundle.bounds_size.y * 0.5,
        );

        assert!(session.enter_group(node_group));
        let wires_before = session.document().iter_connections().count();
        let OpResult::Done(pasted) = session.exec(PasteObjects {
            bundle,
            anchor_center: orig_center,
        }) else {
            panic!("paste into node group");
        };
        assert_eq!(pasted.len(), 2);
        for &id in &pasted {
            assert_eq!(
                session.document().object(id).unwrap().parent(),
                Some(node_group)
            );
        }
        assert_eq!(session.document().iter_connections().count(), wires_before + 1);
        let ports_after = match session.document().object_payload(node_group) {
            Some(Payload::Node(n)) => match n.params {
                NodeParams::NodeGroup(data) => data.ports.len(),
                _ => panic!("expected NodeGroup"),
            },
            _ => panic!("expected Node"),
        };
        assert_eq!(ports_after, ports_before);
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), pasted);

        assert!(session.undo());
        assert_eq!(session.document().iter_connections().count(), wires_before);
        assert!(session.document().object(pasted[0]).is_none());
        assert!(session.redo());
        assert_eq!(session.document().iter_connections().count(), wires_before + 1);
        assert_eq!(
            session.document().object(pasted[0]).unwrap().parent(),
            Some(node_group)
        );
    }
}
