//! `image.replace` — swap the stored pixels of one or more image objects.

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Image, Payload};
use crate::math::Transform2D;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// One image object to rewrite via [`ReplaceImageBytes`].
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceImageItem {
    pub id: ObjectId,
    pub bytes: Vec<u8>,
    /// When set, updates layout width/height. `None` keeps the current size.
    pub size: Option<(f32, f32)>,
    /// When set, updates the object transform in the same undo step.
    pub transform: Option<Transform2D>,
}

impl From<(ObjectId, Vec<u8>)> for ReplaceImageItem {
    fn from((id, bytes): (ObjectId, Vec<u8>)) -> Self {
        Self {
            id,
            bytes,
            size: None,
            transform: None,
        }
    }
}

/// Replaces the asset bytes of each image object and records one undo step.
///
/// By default width and height stay as they are. Pass [`ReplaceImageItem::size`]
/// / [`ReplaceImageItem::transform`] to crop-replace in place. A shared asset
/// used by another object is left in place; only the listed objects point at
/// the new bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceImageBytes {
    pub items: Vec<ReplaceImageItem>,
}

impl OneShot for ReplaceImageBytes {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.items.iter().any(|item| {
            if item.bytes.is_empty()
                || !matches!(document.object_payload(item.id), Some(Payload::Image(_)))
            {
                return false;
            }
            true
        })
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let mut deltas = Vec::new();
        for item in self.items {
            if item.bytes.is_empty() {
                continue;
            }
            let Some(Payload::Image(image)) = session.document.object_payload(item.id) else {
                continue;
            };
            let (width, height) = match item.size {
                Some((w, h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => (w, h),
                _ => (image.width, image.height),
            };
            let asset = session.document.insert_asset_bytes(&item.bytes);
            let size_changed = (width - image.width).abs() > f32::EPSILON
                || (height - image.height).abs() > f32::EPSILON;
            if asset == image.asset && !size_changed {
                session.document.release_payload(&Payload::Image(Image {
                    asset,
                    width: image.width,
                    height: image.height,
                    pip_state: image.pip_state,
                    url: image.url.clone(),
                    opacity: image.opacity,
                }));
            } else {
                let after = Payload::Image(Image {
                    asset,
                    width,
                    height,
                    pip_state: image.pip_state,
                    url: image.url.clone(),
                    opacity: image.opacity,
                });
                let Some(before) = session.document.object_payload(item.id) else {
                    session.document.release_payload(&after);
                    continue;
                };
                // History keeps `before`. `replace_payload` then moves the object's
                // retain onto `after` and adds its own retain, on top of `insert`.
                session.document.retain_payload(&before);
                if !session.document.replace_payload(item.id, after.clone()) {
                    session.document.release_payload(&before);
                    session.document.release_payload(&after);
                    continue;
                }
                session.document.retain_payload(&after);
                session.document.release_payload(&after);
                if before != after {
                    deltas.push(ObjectDelta::Payload {
                        id: item.id,
                        before,
                        after,
                    });
                }
            }

            if let Some(transform) = item.transform {
                let Some(before) = session
                    .document
                    .object(item.id)
                    .map(|object| object.transform())
                else {
                    continue;
                };
                if before != transform && session.document.set_transform(item.id, transform) {
                    deltas.push(ObjectDelta::Transform {
                        id: item.id,
                        before,
                        after: transform,
                    });
                }
            }
        }
        let count = deltas.len();
        if count == 0 {
            return OpResult::Done(0);
        }
        session.commit_held(CommittedEdit::Image, deltas);
        OpResult::Done(count)
    }
}

/// Adds one image object and removes the listed sources in a single undo step.
///
/// Used by Rasterize when Shift is held so the bitmap replaces the selection
/// instead of sitting beside a copy.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceObjectsWithImage {
    pub name: String,
    pub width: f32,
    pub height: f32,
    pub bytes: Vec<u8>,
    pub transform: Transform2D,
    pub parent: Option<ObjectId>,
    pub remove_ids: Vec<ObjectId>,
}

impl OneShot for ReplaceObjectsWithImage {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        if self.bytes.is_empty()
            || !self.width.is_finite()
            || !self.height.is_finite()
            || self.width <= 0.0
            || self.height <= 0.0
        {
            return false;
        }
        if let Some(parent) = self.parent
            && document.object(parent).is_none()
        {
            return false;
        }
        self.remove_ids
            .iter()
            .any(|id| document.object(*id).is_some())
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        let mut remove_set = HashSet::with_capacity(self.remove_ids.len());
        for id in self.remove_ids {
            if session.document.object(id).is_some() {
                crate::data::collect_group_tree(&session.document, id, &mut remove_set);
            }
        }
        // Stack order (back → front) so parent group snapshots stay coherent.
        let remove_ids: Vec<ObjectId> = session
            .document
            .stack_order()
            .into_iter()
            .filter(|id| remove_set.contains(id))
            .collect();
        if remove_ids.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        let mut deltas = Vec::new();
        let mut parent_before = Vec::new();

        for &id in &remove_ids {
            let Some(state) = session.document.snapshot(id) else {
                continue;
            };
            for child in session.document.children(id) {
                if !remove_set.contains(&child) {
                    let parent = session
                        .document
                        .object(child)
                        .and_then(|object| object.parent());
                    parent_before.push((child, parent));
                }
            }
            deltas.push(ObjectDelta::Remove { id, state });
        }
        for (id, connection) in session.document.connections_touching(&remove_set) {
            deltas.push(ObjectDelta::Disconnect { id, connection });
        }

        // Add the replacement before removing sources so arena slots stay
        // disjoint across undo/redo (same rule as pathfinder replacements).
        let valid_parent = self.parent.filter(|parent| {
            !remove_set.contains(parent) && session.document.object(*parent).is_some()
        });
        let Ok(created) = session.document.add_image(
            self.name,
            self.width,
            self.height,
            &self.bytes,
            self.transform,
            valid_parent,
        ) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(state) = session.document.snapshot(created) else {
            let _ = session.document.remove_object(created);
            return OpResult::Rejected(OpReject::PollFailed);
        };
        deltas.push(ObjectDelta::Add { id: created, state });

        for delta in &deltas {
            if let Some(payload) = delta.retained_payload() {
                session.document.retain_payload(payload);
            }
        }
        let flows = crate::ops::delete::FlowDetach::capture(&session.document, &remove_set);
        for id in &remove_ids {
            session.remove_object(*id);
        }
        flows.finish(&session.document, &mut deltas);
        for (child, before) in parent_before {
            let after = session
                .document
                .object(child)
                .and_then(|object| object.parent());
            if before != after {
                deltas.push(ObjectDelta::Parent {
                    id: child,
                    before,
                    after,
                });
            }
        }

        session.select_only(created);
        session.commit_held(CommittedEdit::ObjectAdd, deltas);
        OpResult::Done(created)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec2;
    use crate::ops::{AddObject, DuplicateObjects, NewObject, OpResult};
    use crate::session::Session;

    fn session() -> Session {
        Session::new(Vec2::new(800.0, 600.0))
    }

    fn add_image(session: &mut Session, name: &str, bytes: &[u8]) -> ObjectId {
        match session.exec(AddObject {
            name: name.to_string(),
            object: NewObject::Image {
                width: 40.0,
                height: 20.0,
                bytes: bytes.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add image failed: {reason:?}"),
        }
    }

    fn asset_of(session: &Session, id: ObjectId) -> crate::AssetId {
        match session.document().object_payload(id) {
            Some(Payload::Image(image)) => image.asset,
            other => panic!("expected image, got {other:?}"),
        }
    }

    #[test]
    fn replace_keeps_layout_swaps_bytes_and_undoes_in_one_step() {
        let mut session = session();
        let first = add_image(&mut session, "a", b"pixel-a");
        let second = add_image(&mut session, "b", b"pixel-b");
        let before_first = asset_of(&session, first);
        let before_second = asset_of(&session, second);
        let edits = session.history().len();

        let replaced = session.exec(ReplaceImageBytes {
            items: vec![
                (first, b"pixel-a-flipped".to_vec()).into(),
                (second, b"pixel-b-flipped".to_vec()).into(),
            ],
        });
        assert_eq!(replaced, OpResult::Done(2));
        assert_eq!(session.history().len(), edits + 1);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Image));
        let flipped_first = asset_of(&session, first);
        let flipped_second = asset_of(&session, second);
        assert_ne!(flipped_first, before_first);
        assert_ne!(flipped_second, before_second);
        assert_eq!(
            &session.document().asset_bytes(flipped_first).unwrap()[..],
            b"pixel-a-flipped"
        );
        match session.document().object_payload(first) {
            Some(Payload::Image(image)) => {
                assert_eq!(image.width, 40.0);
                assert_eq!(image.height, 20.0);
            }
            other => panic!("expected image, got {other:?}"),
        }
        assert_eq!(session.document().asset_refs(flipped_first), 2);

        assert!(session.undo());
        assert_eq!(asset_of(&session, first), before_first);
        assert_eq!(asset_of(&session, second), before_second);
        assert_eq!(
            &session.document().asset_bytes(before_first).unwrap()[..],
            b"pixel-a"
        );
        assert!(session.document().asset_refs(flipped_first) >= 1);

        assert!(session.redo());
        assert_eq!(asset_of(&session, first), flipped_first);
        assert_eq!(asset_of(&session, second), flipped_second);
    }

    #[test]
    fn replace_one_image_leaves_a_shared_copy_on_the_old_asset() {
        let mut session = session();
        let original = add_image(&mut session, "photo", b"shared-pixels");
        let shared = asset_of(&session, original);
        session.select_only(original);
        let OpResult::Done(copies) = session.exec(DuplicateObjects) else {
            panic!("duplicate failed");
        };
        let copy = copies[0];
        assert_eq!(asset_of(&session, copy), shared);
        let refs_before = session.document().asset_refs(shared);

        assert_eq!(
            session.exec(ReplaceImageBytes {
                items: vec![(original, b"flipped-pixels".to_vec()).into()],
            }),
            OpResult::Done(1)
        );
        assert_eq!(asset_of(&session, copy), shared);
        assert_ne!(asset_of(&session, original), shared);
        assert!(session.document().asset_refs(shared) >= refs_before);
        assert_eq!(
            &session.document().asset_bytes(shared).unwrap()[..],
            b"shared-pixels"
        );
    }

    #[test]
    fn identical_bytes_do_not_record_history() {
        let mut session = session();
        let id = add_image(&mut session, "photo", b"same-pixels");
        let asset = asset_of(&session, id);
        let refs = session.document().asset_refs(asset);
        let edits = session.history().len();

        assert_eq!(
            session.exec(ReplaceImageBytes {
                items: vec![(id, b"same-pixels".to_vec()).into()],
            }),
            OpResult::Done(0)
        );
        assert_eq!(asset_of(&session, id), asset);
        assert_eq!(session.document().asset_refs(asset), refs);
        assert_eq!(session.history().len(), edits);
    }

    #[test]
    fn replace_can_update_size_and_transform_together() {
        let mut session = session();
        let id = add_image(&mut session, "photo", b"pixels");
        let next = Transform2D {
            translation: Vec2::new(12.0, 8.0),
            ..Transform2D::IDENTITY
        };

        assert_eq!(
            session.exec(ReplaceImageBytes {
                items: vec![ReplaceImageItem {
                    id,
                    bytes: b"cropped".to_vec(),
                    size: Some((16.0, 10.0)),
                    transform: Some(next),
                }],
            }),
            OpResult::Done(2)
        );
        match session.document().object_payload(id) {
            Some(Payload::Image(image)) => {
                assert_eq!(image.width, 16.0);
                assert_eq!(image.height, 10.0);
                assert_eq!(
                    &session.document().asset_bytes(image.asset).unwrap()[..],
                    b"cropped"
                );
            }
            other => panic!("expected image, got {other:?}"),
        }
        assert_eq!(session.document().object(id).unwrap().transform(), next);
        assert!(session.undo());
        match session.document().object_payload(id) {
            Some(Payload::Image(image)) => {
                assert_eq!(image.width, 40.0);
                assert_eq!(image.height, 20.0);
            }
            other => panic!("expected image, got {other:?}"),
        }
    }

    #[test]
    fn replace_objects_with_image_removes_sources_in_one_undo() {
        let mut session = session();
        let a = add_image(&mut session, "a", b"a-pixels");
        let b = add_image(&mut session, "b", b"b-pixels");
        let edits = session.history().len();

        let OpResult::Done(created) = session.exec(ReplaceObjectsWithImage {
            name: "Rasterized.png".into(),
            width: 32.0,
            height: 24.0,
            bytes: b"raster".to_vec(),
            transform: Transform2D {
                translation: Vec2::new(5.0, 6.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
            remove_ids: vec![a, b],
        }) else {
            panic!("replace failed");
        };

        assert!(session.document().object(a).is_none());
        assert!(session.document().object(b).is_none());
        assert!(session.document().object(created).is_some());
        assert_eq!(
            session.selection().iter().collect::<Vec<_>>(),
            vec![created]
        );
        assert_eq!(session.history().len(), edits + 1);

        assert!(session.undo());
        assert!(session.document().object(a).is_some());
        assert!(session.document().object(b).is_some());
        assert!(session.document().object(created).is_none());
    }
}
