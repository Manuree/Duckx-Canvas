//! Operators: the only history-tracked way to edit a session (ROADMAP 2.4).

mod add;
mod align;
mod ascii_artboard;
mod bento;
mod bookmark;
mod color_palette;
mod comic_grid;
mod connect;
mod copy_files;
mod delete;
mod document_block;
mod draw;
mod duplicate;
mod flow;
mod frame;
mod group;
mod history;
mod image;
mod line;
mod meta;
mod node;
mod nudge;
mod paste;
mod path;
mod path_points;
mod rename;
mod reorder;
mod result;
mod scheduled_tasks;
mod share;
mod size;
mod style;
mod text;
mod todo;
mod translate;
mod url;
mod view_state;

pub use add::{AddObject, AddObjectsBatch, NewObject};
pub use align::{
    AlignKind, AlignObjectIds, AlignObjects, AlignTarget, DistributeKind, DistributeObjectIds,
    DistributeObjects, can_align_selection, can_distribute_selection, common_parent_frame,
};
pub use ascii_artboard::SetAsciiArtboard;
pub use bento::ApplyTransforms;
pub use bookmark::SetBookmark;
pub use color_palette::SetColorPalette;
pub use comic_grid::{AssignComicPanelImages, SetComicGrid};
pub use connect::{
    ConnectSockets, DisconnectSockets, DissolveReroute, MoveConnection, MoveConnectionSource,
    PlaceNodeOnWire, RerouteBundleSpec, RewireSocket, SpliceReroutesOnWires,
};
pub use copy_files::SetCopyFiles;
pub use delete::{DeleteObjectIds, DeleteObjects};
pub use document_block::{SetCodeBlock, SetMarkdown};
pub use draw::SetDraw;
pub use duplicate::{
    DuplicateNodeWithWires, DuplicateNodesWithWires, DuplicateObjectIds, DuplicateObjects,
};
pub use flow::{AddFlow, SetFlow, SetFlowEnd};
pub use frame::{
    FrameImport, FrameMember, FrameSnapshot, FrameSyncMode, FrameWire, ImportFrames,
    MergeFrameFrom, SetFrameSource, SetParents, append_frame_snapshot, merge_frame_into_document,
};
pub use group::{
    EnsureGroupInterface, GroupNodes, GroupObjects, GroupObjectsNamed, MakeClippingMask,
    MakeClippingMaskNamed,
    ReleaseClippingMask, UngroupObjects,
};
pub(crate) use history::ObjectDelta;
pub use history::{CommittedEdit, History};
pub use image::{ReplaceImageBytes, ReplaceImageItem, ReplaceObjectsWithImage};
pub use line::SetLine;
pub use meta::{SetDocumentMeta, SetObjectMeta};
pub use node::{
    RemoveBlendLayer, RemoveCustomChannel, ReorderBlendLayer, ReplaceSvgBytes, SetAiNodeOutput,
    SetNode, SetOcrNodeOutput,
};
pub use nudge::{Cardinal, NudgeDistance, NudgeObjectIds, NudgeSelection};
pub use paste::PasteObjects;
pub use path::{
    AlignPathPoints, ConvertSvgToPaths, ConvertTextToPaths, DistributePathPoints, MakeCompoundPath,
    MergePathPoints, OutlineStroke, PathfinderApply, PathfinderOp, ReleaseCompoundPath, SetPath,
    SetPathFillRule, SetPathFromBase, TextPathReplacement,
};
pub use path_points::{
    DeletePathPoints, DeletePathPointsResult, DeletePointsOutcome, PastePathSubpaths,
    TransformPathPoints, delete_path_points_from, extract_path_subpaths_world,
    extract_sibling_path_snap_geometries, hit_path_fill_contours, path_contours_fill_contains,
    path_points_world_aabb, transform_path_points, world_subpath_to_local,
};
pub use rename::RenameObject;
pub use reorder::{ReorderObjectIds, ReorderSelection, StackMove};
pub use result::{OpReject, OpResult};
pub use scheduled_tasks::SetScheduledTasks;
pub use share::ImportSharedNodes;
pub use size::SetObjectSize;
pub use style::ApplyPayloads;
pub use text::SetText;
pub use todo::SetTodoList;
pub use translate::{
    ActiveModalOp, ActiveScaleSnap, HandleKeys, LineEndpoint, ModalKind, ResizeHandle,
    SelectionGroupFrame,
};
pub use url::SetObjectUrl;
pub use view_state::CopyFilesRuntimePatch;

use crate::context::Context;
use crate::data::Document;
use crate::session::Session;

/// A one-shot operator. `poll` must be true before `execute`.
pub trait OneShot {
    type Output;

    fn poll(&self, document: &Document, context: &Context) -> bool;

    fn execute(self, session: &mut Session) -> OpResult<Self::Output>;
}

impl Session {
    /// Runs `op` when no modal gesture is active and `poll` passes.
    ///
    /// A successful execute records one history entry. A later nudge of the same objects rewrites that entry.
    pub fn exec<O: OneShot>(&mut self, op: O) -> OpResult<O::Output> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        if !op.poll(&self.document, &self.context) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        op.execute(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::VectorPath;
    use crate::math::{Transform2D, Vec2};
    use crate::session::Session;

    fn session() -> Session {
        Session::new(Vec2::new(800.0, 600.0))
    }

    fn add_rect(session: &mut Session, name: &str, translation: Vec2) -> crate::ObjectId {
        match session.exec(AddObject {
            name: name.to_string(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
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
    fn add_selects_the_object_and_records_one_edit() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::new(5.0, 6.0));
        assert_eq!(session.document().object_count(), 1);
        assert_eq!(session.selection().active(), Some(id));
        assert_eq!(
            session.history().edits().collect::<Vec<_>>(),
            vec![CommittedEdit::ObjectAdd]
        );
        assert_eq!(
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(5.0, 6.0)
        );
    }

    #[test]
    fn add_rejects_a_missing_parent_without_history() {
        let mut session = session();
        let missing = crate::ObjectId::from_parts(3, 1).unwrap();
        let result = session.exec(AddObject {
            name: "box".to_string(),
            object: NewObject::Path(VectorPath::rectangle(1.0, 1.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: Some(missing),
        });
        assert_eq!(result, OpResult::Rejected(OpReject::PollFailed));
        assert_eq!(session.document().object_count(), 0);
        assert!(session.history().is_empty());
    }

    #[test]
    fn delete_removes_the_selection_as_one_commit() {
        let mut session = session();
        let a = add_rect(&mut session, "a", Vec2::ZERO);
        let b = add_rect(&mut session, "b", Vec2::ZERO);
        session.select_only(a);
        session.select_add(b);
        let result = session.exec(DeleteObjects);
        assert_eq!(result, OpResult::Done(2));
        assert_eq!(session.document().object_count(), 0);
        assert!(session.selection().is_empty());
        assert_eq!(
            session.history().edits().collect::<Vec<_>>(),
            vec![
                CommittedEdit::ObjectAdd,
                CommittedEdit::ObjectAdd,
                CommittedEdit::ObjectDelete
            ]
        );
    }

    #[test]
    fn delete_without_a_selection_records_nothing() {
        let mut session = session();
        assert_eq!(
            session.exec(DeleteObjects),
            OpResult::Rejected(OpReject::PollFailed)
        );
        assert!(session.history().is_empty());
    }

    #[test]
    fn modal_update_does_not_record_history_and_cancel_restores() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::new(5.0, 6.0));
        assert!(session.invoke_translate(Vec2::new(400.0, 300.0)).is_done());
        assert_eq!(session.active_modal(), Some(ModalKind::Translate));
        let before = session.history().len();

        assert!(session.modal_update(Vec2::new(430.0, 310.0)).is_done());
        assert!(session.modal_update(Vec2::new(450.0, 320.0)).is_done());
        assert_eq!(session.history().len(), before);
        assert_eq!(
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(55.0, 26.0)
        );

        assert!(session.modal_cancel().is_done());
        assert_eq!(session.active_modal(), None);
        assert_eq!(session.history().len(), before);
        assert_eq!(
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(5.0, 6.0)
        );
    }

    #[test]
    fn confirm_records_one_translate_and_keeps_the_live_pose() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::new(1.0, 2.0));
        session.invoke_translate(Vec2::new(400.0, 300.0));
        session.modal_update(Vec2::new(410.0, 300.0));
        assert!(session.modal_confirm().is_done());
        assert_eq!(session.active_modal(), None);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::TransformTranslate)
        );
        assert_eq!(
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(11.0, 2.0)
        );
    }

    #[test]
    fn a_second_gesture_does_not_replace_the_active_modal() {
        let mut session = session();
        add_rect(&mut session, "box", Vec2::ZERO);
        session.invoke_translate(Vec2::new(400.0, 300.0));
        session.modal_update(Vec2::new(420.0, 300.0));
        assert_eq!(
            session.invoke_translate(Vec2::new(0.0, 0.0)),
            OpResult::Rejected(OpReject::ModalBusy)
        );
        assert_eq!(
            session.exec(AddObject {
                name: "other".to_string(),
                object: NewObject::Path(VectorPath::rectangle(1.0, 1.0, 0.0)),
                transform: Transform2D::IDENTITY,
                parent: None,
            }),
            OpResult::Rejected(OpReject::ModalBusy)
        );
        assert_eq!(session.active_modal(), Some(ModalKind::Translate));
        assert_eq!(session.document().object_count(), 1);
        session.modal_cancel();
        assert_eq!(
            session
                .document()
                .object(session.selection().active().unwrap())
                .unwrap()
                .transform()
                .translation,
            Vec2::ZERO
        );
    }

    #[test]
    fn undo_translate_touches_only_the_moved_object() {
        let mut session = session();
        let moved = add_rect(&mut session, "moved", Vec2::new(1.0, 2.0));
        let still = add_rect(&mut session, "still", Vec2::new(8.0, 9.0));
        let still_gen = session.document().object(still).unwrap().generation();
        session.select_only(moved);
        session.invoke_translate(Vec2::new(400.0, 300.0));
        session.modal_update(Vec2::new(415.0, 300.0));
        session.modal_confirm();
        assert_eq!(
            session.history().object_ids().collect::<Vec<_>>(),
            vec![moved]
        );
        assert_eq!(
            session.document().object(still).unwrap().generation(),
            still_gen
        );

        assert!(session.undo());
        assert_eq!(
            session
                .document()
                .object(moved)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(1.0, 2.0)
        );
        assert_eq!(
            session.document().object(still).unwrap().generation(),
            still_gen
        );
        assert_eq!(
            session
                .document()
                .object(still)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(8.0, 9.0)
        );

        assert!(session.redo());
        assert_eq!(
            session
                .document()
                .object(moved)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(16.0, 2.0)
        );
        assert_eq!(
            session.document().object(still).unwrap().generation(),
            still_gen
        );
    }

    #[test]
    fn text_edits_coalesce_until_another_commit() {
        let mut session = session();
        let id = match session.exec(AddObject {
            name: "note".into(),
            object: NewObject::Text(crate::Text::new("Text")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add text failed: {reason:?}"),
        };
        let mut text = match session.document().object_payload(id).unwrap() {
            crate::Payload::Text(text) => text,
            other => panic!("expected text, got {other:?}"),
        };
        text.set_content("A");
        assert!(
            session
                .exec(crate::SetText {
                    id,
                    text: text.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        text.set_content("AB");
        assert!(
            session
                .exec(crate::SetText {
                    id,
                    text: text.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 2);
        assert!(session.undo());
        match session.document().object_payload(id).unwrap() {
            crate::Payload::Text(text) => assert_eq!(text.content.as_ref(), "Text"),
            other => panic!("expected text, got {other:?}"),
        }
        assert!(session.redo());
        match session.document().object_payload(id).unwrap() {
            crate::Payload::Text(text) => assert_eq!(text.content.as_ref(), "AB"),
            other => panic!("expected text, got {other:?}"),
        }
    }

    #[test]
    fn undo_and_redo_round_trip_the_same_object_id() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::new(3.0, 4.0));
        assert!(session.undo());
        assert!(session.document().object(id).is_none());
        assert_eq!(session.history().redo_len(), 1);
        assert!(session.redo());
        assert_eq!(
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(3.0, 4.0)
        );
        assert!(session.undo());
        add_rect(&mut session, "next", Vec2::ZERO);
        assert_eq!(session.history().redo_len(), 0);
        assert!(session.document().object(id).is_none());
    }

    fn restack(session: &mut Session, movement: StackMove) -> OpResult<()> {
        session.exec(ReorderSelection { movement })
    }

    fn visible(session: &Session) -> Vec<crate::ObjectId> {
        session.document().query_viewport(crate::Aabb {
            min: Vec2::new(0.0, 0.0),
            max: Vec2::new(10.0, 10.0),
        })
    }

    #[test]
    fn reorder_moves_the_selection_through_the_stack() {
        let mut session = session();
        let a = add_rect(&mut session, "a", Vec2::ZERO);
        let b = add_rect(&mut session, "b", Vec2::ZERO);
        let c = add_rect(&mut session, "c", Vec2::ZERO);
        session.select_only(b);

        assert!(restack(&mut session, StackMove::Forward).is_done());
        assert_eq!(session.document().stack_order(), vec![a, c, b]);
        assert!(restack(&mut session, StackMove::Backward).is_done());
        assert_eq!(session.document().stack_order(), vec![a, b, c]);
        assert!(restack(&mut session, StackMove::Front).is_done());
        assert_eq!(session.document().stack_order(), vec![a, c, b]);
        assert_eq!(session.document().hit_test(Vec2::new(5.0, 5.0)), Some(b));

        let edits = session.history().len();
        assert_eq!(
            restack(&mut session, StackMove::Front),
            OpResult::Rejected(OpReject::PollFailed)
        );
        assert_eq!(
            restack(&mut session, StackMove::Forward),
            OpResult::Rejected(OpReject::PollFailed)
        );
        assert_eq!(session.history().len(), edits);

        assert!(restack(&mut session, StackMove::Back).is_done());
        assert_eq!(session.document().stack_order(), vec![b, a, c]);
        let edits = session.history().len();
        assert_eq!(
            restack(&mut session, StackMove::Back),
            OpResult::Rejected(OpReject::PollFailed)
        );
        assert_eq!(session.history().len(), edits);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::ZOrder));
    }

    #[test]
    fn undo_and_redo_restore_the_stack_order() {
        let mut session = session();
        let a = add_rect(&mut session, "a", Vec2::ZERO);
        let b = add_rect(&mut session, "b", Vec2::ZERO);
        let c = add_rect(&mut session, "c", Vec2::ZERO);
        session.select_only(a);
        assert!(restack(&mut session, StackMove::Front).is_done());
        assert_eq!(visible(&session), vec![b, c, a]);

        assert!(session.undo());
        assert_eq!(session.document().stack_order(), vec![a, b, c]);
        assert_eq!(visible(&session), vec![a, b, c]);
        assert_eq!(session.document().hit_test(Vec2::new(5.0, 5.0)), Some(c));

        assert!(session.redo());
        assert_eq!(session.document().stack_order(), vec![b, c, a]);
        assert_eq!(visible(&session), vec![b, c, a]);
        assert_eq!(session.document().hit_test(Vec2::new(5.0, 5.0)), Some(a));

        let d = add_rect(&mut session, "d", Vec2::ZERO);
        assert_eq!(session.document().stack_order(), vec![b, c, a, d]);
    }

    #[test]
    fn undo_reorder_then_add_does_not_reuse_a_restored_z() {
        let mut session = session();
        let a = add_rect(&mut session, "a", Vec2::ZERO);
        let b = add_rect(&mut session, "b", Vec2::ZERO);
        let c = add_rect(&mut session, "c", Vec2::ZERO);
        session.select_only(b);
        assert!(session.exec(DeleteObjects).is_done());
        session.select_only(a);
        assert!(restack(&mut session, StackMove::Front).is_done());
        assert!(session.undo());

        let d = add_rect(&mut session, "d", Vec2::ZERO);
        let z = |id| session.document().object(id).unwrap().z_index();
        assert!(z(d) > z(a));
        assert!(z(d) > z(c));
        assert_ne!(z(a), z(c));
        assert_eq!(session.document().stack_order(), vec![a, c, d]);
        assert_eq!(session.document().hit_test(Vec2::new(5.0, 5.0)), Some(d));
    }

    #[test]
    fn duplicate_offsets_shares_bytes_selects_and_undoes() {
        let mut session = session();
        let rect = add_rect(&mut session, "box", Vec2::new(1.0, 2.0));
        let photo = match session.exec(AddObject {
            name: "photo".to_string(),
            object: NewObject::Image {
                width: 4.0,
                height: 4.0,
                bytes: b"pixel-buffer-dup".to_vec(),
            },
            transform: Transform2D {
                translation: Vec2::new(10.0, 20.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add image failed: {reason:?}"),
        };
        let asset = match session.document().object_payload(photo) {
            Some(crate::Payload::Image(image)) => image.asset,
            other => panic!("expected image, got {other:?}"),
        };
        let ptr = std::sync::Arc::as_ptr(&session.document().asset_bytes(asset).unwrap());
        let refs = session.document().asset_refs(asset);
        session.select_only(photo);
        session.select_add(rect);
        let edits = session.history().len();

        let copies = match session.exec(DuplicateObjects) {
            OpResult::Done(copies) => copies,
            OpResult::Rejected(reason) => panic!("duplicate failed: {reason:?}"),
        };
        assert_eq!(copies.len(), 2);
        assert_eq!(session.document().object_count(), 4);
        let translation = |id| {
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation
        };
        assert_eq!(translation(copies[0]), Vec2::new(25.0, 26.0));
        assert_eq!(translation(copies[1]), Vec2::new(34.0, 44.0));
        match session.document().object_payload(copies[1]) {
            Some(crate::Payload::Image(image)) => assert_eq!(image.asset, asset),
            other => panic!("expected image, got {other:?}"),
        }
        assert_eq!(session.document().asset_count(), 1);
        assert!(session.document().asset_refs(asset) > refs);
        assert_eq!(
            std::sync::Arc::as_ptr(&session.document().asset_bytes(asset).unwrap()),
            ptr
        );
        assert_eq!(
            session.selection().iter().collect::<Vec<_>>(),
            copies.clone()
        );
        assert_eq!(session.selection().active(), Some(copies[1]));
        assert_eq!(session.history().len(), edits + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::ObjectDuplicate)
        );

        assert!(session.undo());
        assert_eq!(session.document().object_count(), 2);
        assert!(
            copies
                .iter()
                .all(|id| session.document().object(*id).is_none())
        );
        assert!(session.document().object(photo).is_some());
        assert_eq!(session.document().asset_count(), 1);
    }

    #[test]
    fn undo_delete_keeps_the_image_bytes_shared() {
        let mut session = session();
        let pixels = b"pixel-buffer-undo";
        let id = match session.exec(AddObject {
            name: "photo".to_string(),
            object: NewObject::Image {
                width: 4.0,
                height: 4.0,
                bytes: pixels.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add image failed: {reason:?}"),
        };
        let asset = match session.document().object_payload(id) {
            Some(crate::Payload::Image(image)) => image.asset,
            other => panic!("expected image, got {other:?}"),
        };
        let ptr = std::sync::Arc::as_ptr(&session.document().asset_bytes(asset).unwrap());
        session.select_only(id);
        assert!(session.exec(DeleteObjects).is_done());
        let held = session
            .document()
            .asset_bytes(asset)
            .expect("history keeps the asset");
        assert_eq!(std::sync::Arc::as_ptr(&held), ptr);

        assert!(session.undo());
        let restored = session.document().asset_bytes(asset).unwrap();
        assert_eq!(std::sync::Arc::as_ptr(&restored), ptr);
        assert_eq!(&restored[..], pixels);
        assert!(session.document().object(id).is_some());
        assert_eq!(session.document().asset_count(), 1);
    }
}
