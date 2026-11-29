//! `node.set` — replace a `NodePayload` with burst coalescing.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, NodePayload, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Replaces the [`NodePayload`] of `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetNode {
    pub id: ObjectId,
    pub node: NodePayload,
    pub coalesce: bool,
}

impl OneShot for SetNode {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(Payload::Node(existing)) = document.object_payload(self.id) else {
            return false;
        };
        existing.kind() == self.node.kind()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut next = self.node;
        next.sync_height();
        let after = Payload::Node(next);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.node_burst == Some(self.id)
            && session.history.amend_node(self.id, after.clone())
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Node,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.node_burst = self.coalesce.then_some(self.id);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{NodeKind, NodeParams};
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, HandleKeys, NewObject, ResizeHandle};

    #[test]
    fn node_edits_coalesce_and_undo_cleanly() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Invert".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Invert)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add node");
        };

        let Payload::Node(mut node) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        node.params = NodeParams::Invert { amount: 42.0 };
        assert!(
            session
                .exec(SetNode {
                    id,
                    node: node.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        node.params = NodeParams::Invert { amount: 75.0 };
        assert!(
            session
                .exec(SetNode {
                    id,
                    node,
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 2);
        assert!(session.undo());
        let Payload::Node(undone) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert_eq!(undone.params, NodeParams::Invert { amount: 100.0 });
        assert!(session.redo());
        let Payload::Node(redone) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert_eq!(redone.params, NodeParams::Invert { amount: 75.0 });
    }

    #[test]
    fn node_resize_locks_frame_and_ctrl_scales_content() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Invert".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Invert)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add node");
        };
        let Payload::Node(start) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        let start_w = start.width;
        let start_h = start.height;
        assert!((start.content_scale - 1.0).abs() < 1e-4);
        assert!(start.width_locked);
        assert!(!start.height_locked);

        assert!(session.invoke_scale(ResizeHandle::East, id).is_done());
        let target = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(480.0, start_h * 0.5));
        assert!(session.modal_update(target).is_done());
        let Payload::Node(plain) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert!((plain.width - 480.0).abs() < 1e-2);
        assert!((plain.height - start_h).abs() < 1e-2);
        assert!((plain.content_scale - 1.0).abs() < 1e-4);
        assert!(plain.width_locked);
        assert!(!plain.height_locked);
        assert_eq!(plain.params, NodeParams::Invert { amount: 100.0 });

        let ctrl = HandleKeys {
            shift: false,
            control: true,
            alt: false,
        };
        assert!(session.modal_update_keys(target, ctrl).is_done());
        let Payload::Node(scaled) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert!((scaled.width - 480.0).abs() < 1e-2);
        assert!((scaled.content_scale - 1.5).abs() < 1e-2);
        assert!(scaled.width_locked);
        assert!(!scaled.height_locked);
        assert_eq!(scaled.params, NodeParams::Invert { amount: 100.0 });

        let history_before = session.history().len();
        assert!(session.modal_cancel().is_done());
        assert_eq!(session.history().len(), history_before);
        let Payload::Node(cancelled) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert!((cancelled.width - start_w).abs() < 1e-3);
        assert!((cancelled.height - start_h).abs() < 1e-3);
        assert!((cancelled.content_scale - 1.0).abs() < 1e-4);
        assert!(cancelled.width_locked);
        assert!(!cancelled.height_locked);
        assert_eq!(cancelled.params, NodeParams::Invert { amount: 100.0 });

        assert!(session.invoke_scale(ResizeHandle::East, id).is_done());
        assert!(session.modal_update_keys(target, ctrl).is_done());
        assert!(session.modal_confirm().is_done());
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(crate::CommittedEdit::TransformScale)
        );
        assert!(session.undo());
        assert_eq!(session.history().len(), history_before);
        let Payload::Node(undone) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert!((undone.width - start_w).abs() < 1e-3);
        assert!((undone.content_scale - 1.0).abs() < 1e-4);
        assert!(undone.width_locked);
        assert!(!undone.height_locked);
        assert_eq!(undone.params, NodeParams::Invert { amount: 100.0 });
    }
}
