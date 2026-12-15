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

        let mut inserted_ids: Vec<ObjectId> = Vec::with_capacity(bundle.objects.len());
        for obj in &bundle.objects {
            let mut transform = obj.transform;
            transform.translation.x += shift.x;
            transform.translation.y += shift.y;
            match session.document.insert_cloned_with_payload(
                obj.name.clone(),
                obj.payload.clone(),
                transform,
                None,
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

        session.select_set(inserted_ids.iter().copied());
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
}
