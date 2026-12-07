//! `comic_grid.set` and `comic_grid.assign_images` — cut-tree, panel images, and style operators.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{ComicGrid, Document, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Replaces the [`ComicGrid`] payload of `id` with optional burst coalescing.
#[derive(Clone, Debug, PartialEq)]
pub struct SetComicGrid {
    pub id: ObjectId,
    pub grid: ComicGrid,
    pub coalesce: bool,
}

impl OneShot for SetComicGrid {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::ComicGrid(_))
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::ComicGrid(self.grid);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce && session.matches_single_burst(CommittedEdit::ComicGrid, self.id) {
            if !session.document.retain_payload_checked(&after) {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            if let Some(old_slot) = session.history.amend_comic_grid(self.id, after.clone()) {
                if !session.document.replace_payload(self.id, after) {
                    let _ = session.history.amend_comic_grid(self.id, old_slot);
                    return OpResult::Rejected(OpReject::PollFailed);
                }
                session.document.release_payload(&old_slot);
                return OpResult::Done(());
            }
            session.document.release_payload(&after);
        }

        // Retain `before` assets before replacing the document slot so sole-owner
        // panel images stay alive in the history delta.
        session.document.retain_payload(&before);
        if !session.document.replace_payload(self.id, after.clone()) {
            session.document.release_payload(&before);
            return OpResult::Rejected(OpReject::PollFailed);
        }
        if !session.document.retain_payload_checked(&after) {
            let _ = session.document.replace_payload(self.id, before.clone());
            session.document.release_payload(&before);
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit_held(
            CommittedEdit::ComicGrid,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::ComicGrid, self.id, self.coalesce);
        OpResult::Done(())
    }
}

/// Inserts raw image byte buffers into the asset store and assigns them to target panel leaves
/// of [`ComicGrid`] `id` in a single undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct AssignComicPanelImages {
    pub id: ObjectId,
    pub assignments: Vec<(u32, Vec<u8>)>,
}

impl OneShot for AssignComicPanelImages {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        !self.assignments.is_empty()
            && matches!(
                document.object_payload(self.id),
                Some(Payload::ComicGrid(_))
            )
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let Some(Payload::ComicGrid(mut grid)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut temp_assets = Vec::with_capacity(self.assignments.len());
        let mut assigned = 0usize;
        for (leaf_id, bytes) in self.assignments {
            if bytes.is_empty() {
                continue;
            }
            let asset = session.document.insert_asset_bytes(&bytes);
            temp_assets.push(asset);
            if grid.set_leaf_image(leaf_id, Some(asset)) {
                assigned += 1;
            }
        }
        if assigned == 0 {
            for asset in temp_assets {
                session
                    .document
                    .release_payload(&Payload::Image(crate::Image {
                        asset,
                        width: 1.0,
                        height: 1.0,
                        pip_state: None,
                        url: None,
                        opacity: 1.0,
                    }));
            }
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let result = SetComicGrid {
            id: self.id,
            grid,
            coalesce: false,
        }
        .execute(session);
        // Drop the temporary insert retains so only document + history holds remain.
        for asset in temp_assets {
            session
                .document
                .release_payload(&Payload::Image(crate::Image {
                    asset,
                    width: 1.0,
                    height: 1.0,
                    pip_state: None,
                    url: None,
                    opacity: 1.0,
                }));
        }
        match result {
            OpResult::Done(()) => OpResult::Done(assigned),
            OpResult::Rejected(reason) => OpResult::Rejected(reason),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_digest;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, DeleteObjects, NewObject};

    #[test]
    fn split_and_collapse_undo_redo_cleanly() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Comic Grid".into(),
            object: NewObject::ComicGrid(ComicGrid::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add comic grid");
        };

        let Payload::ComicGrid(mut grid) = session.document().object_payload(id).unwrap() else {
            panic!("comic payload");
        };
        let cut = grid
            .root
            .split_leaf(0, true, 12.0, 0.4, &mut grid.next_node_id)
            .unwrap();
        assert!(
            session
                .exec(SetComicGrid {
                    id,
                    grid: grid.clone(),
                    coalesce: false,
                })
                .is_done()
        );
        assert_eq!(
            match session.document().object_payload(id).unwrap() {
                Payload::ComicGrid(g) => g.evaluate().leaves.len(),
                _ => 0,
            },
            2
        );

        assert!(grid.root.collapse_cut(cut));
        assert!(
            session
                .exec(SetComicGrid {
                    id,
                    grid,
                    coalesce: false,
                })
                .is_done()
        );
        assert_eq!(
            match session.document().object_payload(id).unwrap() {
                Payload::ComicGrid(g) => g.evaluate().leaves.len(),
                _ => 0,
            },
            1
        );

        assert!(session.undo());
        assert_eq!(
            match session.document().object_payload(id).unwrap() {
                Payload::ComicGrid(g) => g.evaluate().leaves.len(),
                _ => 0,
            },
            2
        );
        assert!(session.undo());
        assert_eq!(
            match session.document().object_payload(id).unwrap() {
                Payload::ComicGrid(g) => g.evaluate().leaves.len(),
                _ => 0,
            },
            1
        );
        assert!(session.redo());
        assert_eq!(
            match session.document().object_payload(id).unwrap() {
                Payload::ComicGrid(g) => g.evaluate().leaves.len(),
                _ => 0,
            },
            2
        );
    }

    #[test]
    fn coalesced_panel_zoom_undos_in_one_step() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Comic Grid".into(),
            object: NewObject::ComicGrid(ComicGrid::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add comic grid");
        };
        let bytes = b"panel-zoom-bytes".to_vec();
        let asset = content_digest(&bytes);
        assert_eq!(
            session.exec(AssignComicPanelImages {
                id,
                assignments: vec![(0, bytes)],
            }),
            OpResult::Done(1)
        );
        assert_eq!(session.document().asset_count(), 1);

        let Payload::ComicGrid(mut grid) = session.document().object_payload(id).unwrap() else {
            panic!("comic payload");
        };
        grid.set_leaf_content_transform(0, (10.0, 5.0), 1.5);
        assert!(
            session
                .exec(SetComicGrid {
                    id,
                    grid: grid.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        grid.set_leaf_content_transform(0, (20.0, -5.0), 2.25);
        assert!(
            session
                .exec(SetComicGrid {
                    id,
                    grid,
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 3);
        assert!(session.undo());
        let Payload::ComicGrid(undone) = session.document().object_payload(id).unwrap() else {
            panic!("comic payload");
        };
        assert_eq!(undone.leaf_content_transform(0), Some(((0.0, 0.0), 1.0)));
        assert_eq!(undone.leaf_image(0), Some(asset));
    }

    #[test]
    fn panel_image_survives_clear_and_source_delete_until_history_discards() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let bytes = b"shared-panel-bytes".to_vec();
        let asset = content_digest(&bytes);

        let OpResult::Done(img_id) = session.exec(AddObject {
            name: "Photo".into(),
            object: NewObject::Image {
                width: 100.0,
                height: 100.0,
                bytes: bytes.clone(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        let OpResult::Done(grid_id) = session.exec(AddObject {
            name: "Comic".into(),
            object: NewObject::ComicGrid(ComicGrid::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add comic");
        };

        let Payload::ComicGrid(mut grid) = session.document().object_payload(grid_id).unwrap()
        else {
            panic!("comic payload");
        };
        grid.set_leaf_image(0, Some(asset));
        assert!(
            session
                .exec(SetComicGrid {
                    id: grid_id,
                    grid: grid.clone(),
                    coalesce: false,
                })
                .is_done()
        );

        // Delete source image object; comic grid must still retain the asset.
        session.select_only(img_id);
        assert!(session.exec(DeleteObjects).is_done());
        assert!(session.document().asset_bytes(asset).is_some());

        // Clear panel image; history still retains it for undo.
        grid.set_leaf_image(0, None);
        assert!(
            session
                .exec(SetComicGrid {
                    id: grid_id,
                    grid,
                    coalesce: false,
                })
                .is_done()
        );
        assert!(session.document().asset_bytes(asset).is_some());

        // Undo clearing the panel image restores it cleanly.
        assert!(session.undo());
        let Payload::ComicGrid(restored) = session.document().object_payload(grid_id).unwrap()
        else {
            panic!("comic payload");
        };
        assert_eq!(restored.leaf_image(0), Some(asset));

        // Undo everything back to empty document and push a new op to flush redo stack.
        while session.undo() {}
        let _ = session.exec(AddObject {
            name: "Flush".into(),
            object: NewObject::ComicGrid(ComicGrid::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        });
        assert_eq!(session.document().asset_count(), 0);
        assert_eq!(session.document().asset_refs(asset), 0);
    }
}
