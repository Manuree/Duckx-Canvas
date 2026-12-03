//! `image.replace` — swap the stored pixels of one or more image objects.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Image, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpResult};
use crate::session::Session;

/// Replaces the asset bytes of each image object and records one undo step.
///
/// Width and height stay as they are. A shared asset used by another object is
/// left in place; only the listed objects point at the new bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceImageBytes {
    pub items: Vec<(ObjectId, Vec<u8>)>,
}

impl OneShot for ReplaceImageBytes {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.items.iter().any(|(id, bytes)| {
            !bytes.is_empty() && matches!(document.object_payload(*id), Some(Payload::Image(_)))
        })
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let mut deltas = Vec::new();
        for (id, bytes) in self.items {
            if bytes.is_empty() {
                continue;
            }
            let Some(Payload::Image(image)) = session.document.object_payload(id) else {
                continue;
            };
            let asset = session.document.insert_asset_bytes(&bytes);
            if asset == image.asset {
                session.document.release_payload(&Payload::Image(Image {
                    asset,
                    width: image.width,
                    height: image.height,
                    pip_state: image.pip_state,
                    url: image.url.clone(),
                }));
                continue;
            }
            let after = Payload::Image(Image {
                asset,
                width: image.width,
                height: image.height,
                pip_state: image.pip_state,
                url: image.url.clone(),
            });
            let Some(before) = session.document.object_payload(id) else {
                session.document.release_payload(&after);
                continue;
            };
            // History keeps `before`. `replace_payload` then moves the object's
            // retain onto `after` and adds its own retain, on top of `insert`.
            session.document.retain_payload(&before);
            if !session.document.replace_payload(id, after.clone()) {
                session.document.release_payload(&before);
                session.document.release_payload(&after);
                continue;
            }
            session.document.retain_payload(&after);
            session.document.release_payload(&after);
            deltas.push(ObjectDelta::Payload { id, before, after });
        }
        let count = deltas.len();
        if count == 0 {
            return OpResult::Done(0);
        }
        session.commit_held(CommittedEdit::Image, deltas);
        OpResult::Done(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Transform2D, Vec2};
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
                (first, b"pixel-a-flipped".to_vec()),
                (second, b"pixel-b-flipped".to_vec()),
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
                items: vec![(original, b"flipped-pixels".to_vec())],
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
                items: vec![(id, b"same-pixels".to_vec())],
            }),
            OpResult::Done(0)
        );
        assert_eq!(asset_of(&session, id), asset);
        assert_eq!(session.document().asset_refs(asset), refs);
        assert_eq!(session.history().len(), edits);
    }
}
