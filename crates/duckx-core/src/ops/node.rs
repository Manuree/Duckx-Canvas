//! `node.set` — replace a `NodePayload` with burst coalescing.

use std::collections::HashSet;

use crate::ConnectionId;
use crate::ObjectId;
use crate::context::Context;
use crate::data::{
    ChannelMode, Connection, Document, NodeParams, NodePayload, Payload, SocketDir, SocketKey,
    input_accepts, socket_defs,
};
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
        let Payload::Node(prev) = &before else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut next = self.node;
        next.sync_after_edit(prev);
        let prev_group_keys: HashSet<SocketKey> = match &prev.params {
            NodeParams::NodeGroup(data) => data.ports.iter().map(|p| p.key).collect(),
            _ => HashSet::new(),
        };
        let added_group_keys: HashSet<SocketKey> = match &next.params {
            NodeParams::NodeGroup(data) => data
                .ports
                .iter()
                .map(|p| p.key)
                .filter(|k| !prev_group_keys.contains(k))
                .collect(),
            _ => HashSet::new(),
        };
        let after = Payload::Node(next);
        if before == after {
            return OpResult::Done(());
        }
        let after_sockets = socket_defs(&after);
        let mut pruned: Vec<(ConnectionId, Connection)> = Vec::new();
        for (cid, conn) in session.document.connections_to(self.id) {
            let compatible = after_sockets
                .iter()
                .find(|s| s.dir == SocketDir::In && s.key == conn.to_socket)
                .is_some_and(|to_def| {
                    session
                        .document
                        .get_socket(conn.from_object, conn.from_socket, SocketDir::Out)
                        .is_some_and(|from_def| input_accepts(from_def.ty, to_def))
                });
            if !compatible {
                pruned.push((cid, conn));
            }
        }
        for (cid, conn) in session.document.connections_from(self.id) {
            let compatible = after_sockets
                .iter()
                .find(|s| s.dir == SocketDir::Out && s.key == conn.from_socket)
                .is_some_and(|from_def| {
                    session
                        .document
                        .get_socket(conn.to_object, conn.to_socket, SocketDir::In)
                        .is_some_and(|to_def| input_accepts(from_def.ty, &to_def))
                });
            if !compatible {
                pruned.push((cid, conn));
            }
        }

        if pruned.is_empty()
            && self.coalesce
            && session.matches_single_burst(CommittedEdit::Node, self.id)
            && session
                .history
                .amend_single_payload(CommittedEdit::Node, self.id, after.clone())
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let mut deltas = Vec::with_capacity(pruned.len() + 1);
        for (cid, connection) in &pruned {
            if session.document.disconnect(*cid) {
                deltas.push(ObjectDelta::Disconnect {
                    id: *cid,
                    connection: *connection,
                });
            }
        }
        deltas.push(ObjectDelta::Payload {
            id: self.id,
            before,
            after,
        });
        if crate::data::is_node_group(&session.document, self.id) {
            deltas.extend(crate::ops::group::install_group_interface_for_edit(
                &mut session.document,
                self.id,
                Some(&added_group_keys),
            ));
        }
        session.commit(CommittedEdit::Node, deltas);
        session.set_single_burst(
            CommittedEdit::Node,
            self.id,
            self.coalesce && pruned.is_empty(),
        );
        OpResult::Done(())
    }
}

/// Removes custom channel `index` from a [`crate::data::NodeKind::Channels`] node,
/// dropping any wires on that slot and shifting higher custom-channel wires down by one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoveCustomChannel {
    pub id: ObjectId,
    pub index: usize,
}

impl OneShot for RemoveCustomChannel {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(Payload::Node(node)) = document.object_payload(self.id) else {
            return false;
        };
        matches!(
            &node.params,
            NodeParams::Channels { custom_channels, .. } if self.index < custom_channels.len()
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Payload::Node(prev) = &before else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut node = prev.clone();
        let NodeParams::Channels {
            mode,
            ref mut custom_channels,
        } = node.params
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if self.index >= custom_channels.len() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        custom_channels.remove(self.index);
        node.sync_after_edit(prev);
        let after = Payload::Node(node);

        let mut affected: Vec<(ConnectionId, Connection, Option<usize>)> = Vec::new();
        for (cid, conn) in session.document.connections_to(self.id) {
            if let Some(slot) = conn.to_socket.custom_channel_index()
                && slot >= self.index
            {
                let next_slot = if mode == ChannelMode::Combine && slot > self.index {
                    Some(slot - 1)
                } else {
                    None
                };
                affected.push((cid, conn, next_slot));
            }
        }
        for (cid, conn) in session.document.connections_from(self.id) {
            if let Some(slot) = conn.from_socket.custom_channel_index()
                && slot >= self.index
            {
                let next_slot = if mode == ChannelMode::Separate && slot > self.index {
                    Some(slot - 1)
                } else {
                    None
                };
                affected.push((cid, conn, next_slot));
            }
        }

        let mut deltas = Vec::with_capacity(affected.len() * 2 + 1);
        for (cid, conn, _) in &affected {
            if session.document.disconnect(*cid) {
                deltas.push(ObjectDelta::Disconnect {
                    id: *cid,
                    connection: *conn,
                });
            }
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            for (cid, conn, _) in affected {
                session.document.restore_connection(cid, conn);
            }
            return OpResult::Rejected(OpReject::PollFailed);
        }
        deltas.push(ObjectDelta::Payload {
            id: self.id,
            before,
            after,
        });
        for (_, conn, next_slot) in affected {
            let Some(next_idx) = next_slot else {
                continue;
            };
            let Some(&next_key) = SocketKey::CUSTOM_CHANNELS.get(next_idx) else {
                continue;
            };
            let (from_obj, from_sock, to_obj, to_sock) = if conn.to_object == self.id {
                (conn.from_object, conn.from_socket, self.id, next_key)
            } else {
                (self.id, next_key, conn.to_object, conn.to_socket)
            };
            if let Ok(new_cid) = session
                .document
                .connect(from_obj, from_sock, to_obj, to_sock)
                && let Some(new_conn) = session.document.connection(new_cid)
            {
                deltas.push(ObjectDelta::Connect {
                    id: new_cid,
                    connection: new_conn,
                });
            }
        }
        session.commit(CommittedEdit::Node, deltas);
        OpResult::Done(())
    }
}

/// Removes blend layer `index` from a [`crate::data::NodeKind::BlendingEffect`] ("Layers") node,
/// dropping any wires on that layer and shifting higher layer image/opacity wires down by one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoveBlendLayer {
    pub id: ObjectId,
    pub index: usize,
}

impl OneShot for RemoveBlendLayer {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(Payload::Node(node)) = document.object_payload(self.id) else {
            return false;
        };
        matches!(
            &node.params,
            NodeParams::BlendingEffect { layers } if layers.len() > 1 && self.index < layers.len()
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Payload::Node(prev) = &before else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut node = prev.clone();
        let NodeParams::BlendingEffect { ref mut layers } = node.params else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if layers.len() <= 1 || self.index >= layers.len() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        layers.remove(self.index);
        node.sync_after_edit(prev);
        let after = Payload::Node(node);

        let mut affected: Vec<(ConnectionId, Connection, Option<SocketKey>)> = Vec::new();
        for (cid, conn) in session.document.connections_to(self.id) {
            if let Some(slot) = conn.to_socket.blend_layer_image_index()
                && slot >= self.index
            {
                let next_key = if slot > self.index {
                    SocketKey::BLEND_LAYER_IMAGES.get(slot - 1).copied()
                } else {
                    None
                };
                affected.push((cid, conn, next_key));
            } else if let Some(slot) = conn.to_socket.blend_layer_opacity_index()
                && slot >= self.index
            {
                let next_key = if slot > self.index {
                    SocketKey::BLEND_LAYER_OPACITIES.get(slot - 1).copied()
                } else {
                    None
                };
                affected.push((cid, conn, next_key));
            }
        }

        let mut deltas = Vec::with_capacity(affected.len() * 2 + 1);
        for (cid, conn, _) in &affected {
            if session.document.disconnect(*cid) {
                deltas.push(ObjectDelta::Disconnect {
                    id: *cid,
                    connection: *conn,
                });
            }
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            for (cid, conn, _) in affected {
                session.document.restore_connection(cid, conn);
            }
            return OpResult::Rejected(OpReject::PollFailed);
        }
        deltas.push(ObjectDelta::Payload {
            id: self.id,
            before,
            after,
        });
        for (_, conn, next_socket) in affected {
            let Some(to_sock) = next_socket else {
                continue;
            };
            if let Ok(new_cid) = session.document.connect(
                conn.from_object,
                conn.from_socket,
                self.id,
                to_sock,
            ) && let Some(new_conn) = session.document.connection(new_cid)
            {
                deltas.push(ObjectDelta::Connect {
                    id: new_cid,
                    connection: new_conn,
                });
            }
        }
        session.commit(CommittedEdit::Node, deltas);
        OpResult::Done(())
    }
}

/// Moves blend layer `from_index` to `to_index` on a [`crate::data::NodeKind::BlendingEffect`]
/// ("Layers") node, remapping connected image and opacity wires to follow their layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReorderBlendLayer {
    pub id: ObjectId,
    pub from_index: usize,
    pub to_index: usize,
}

impl ReorderBlendLayer {
    fn mapped_slot(&self, slot: usize) -> usize {
        if slot == self.from_index {
            self.to_index
        } else if self.from_index < self.to_index
            && slot > self.from_index
            && slot <= self.to_index
        {
            slot - 1
        } else if self.to_index < self.from_index
            && slot >= self.to_index
            && slot < self.from_index
        {
            slot + 1
        } else {
            slot
        }
    }
}

impl OneShot for ReorderBlendLayer {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(Payload::Node(node)) = document.object_payload(self.id) else {
            return false;
        };
        matches!(
            &node.params,
            NodeParams::BlendingEffect { layers }
                if self.from_index < layers.len()
                    && self.to_index < layers.len()
                    && self.from_index != self.to_index
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Payload::Node(prev) = &before else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut node = prev.clone();
        let NodeParams::BlendingEffect { ref mut layers } = node.params else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if self.from_index >= layers.len()
            || self.to_index >= layers.len()
            || self.from_index == self.to_index
        {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let layer = layers.remove(self.from_index);
        layers.insert(self.to_index, layer);
        node.sync_after_edit(prev);
        let after = Payload::Node(node);

        let mut affected: Vec<(ConnectionId, Connection, SocketKey)> = Vec::new();
        for (cid, conn) in session.document.connections_to(self.id) {
            if let Some(slot) = conn.to_socket.blend_layer_image_index() {
                let next_slot = self.mapped_slot(slot);
                if next_slot != slot
                    && let Some(&next_key) = SocketKey::BLEND_LAYER_IMAGES.get(next_slot)
                {
                    affected.push((cid, conn, next_key));
                }
            } else if let Some(slot) = conn.to_socket.blend_layer_opacity_index() {
                let next_slot = self.mapped_slot(slot);
                if next_slot != slot
                    && let Some(&next_key) = SocketKey::BLEND_LAYER_OPACITIES.get(next_slot)
                {
                    affected.push((cid, conn, next_key));
                }
            }
        }

        let mut deltas = Vec::with_capacity(affected.len() * 2 + 1);
        for (cid, conn, _) in &affected {
            if session.document.disconnect(*cid) {
                deltas.push(ObjectDelta::Disconnect {
                    id: *cid,
                    connection: *conn,
                });
            }
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            for (cid, conn, _) in affected {
                session.document.restore_connection(cid, conn);
            }
            return OpResult::Rejected(OpReject::PollFailed);
        }
        deltas.push(ObjectDelta::Payload {
            id: self.id,
            before,
            after,
        });
        for (_, conn, to_sock) in affected {
            if let Ok(new_cid) = session.document.connect(
                conn.from_object,
                conn.from_socket,
                self.id,
                to_sock,
            ) && let Some(new_conn) = session.document.connection(new_cid)
            {
                deltas.push(ObjectDelta::Connect {
                    id: new_cid,
                    connection: new_conn,
                });
            }
        }
        session.commit(CommittedEdit::Node, deltas);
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

    #[test]
    fn set_node_prunes_dangling_wires_and_remove_custom_channel_shifts_wires_atomically() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(src_a) = session.exec(AddObject {
            name: "SrcA".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Color)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        let OpResult::Done(src_b) = session.exec(AddObject {
            name: "SrcB".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Color)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        let OpResult::Done(channels) = session.exec(AddObject {
            name: "Channels".into(),
            object: NewObject::Node(NodePayload::from_params(
                NodeParams::Channels {
                    mode: ChannelMode::Combine,
                    custom_channels: vec!["Alpha 1".into(), "Roughness".into()],
                },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        assert!(
            session
                .exec(crate::ops::ConnectSockets {
                    from_object: src_a,
                    from_socket: SocketKey::IMAGE,
                    to_object: channels,
                    to_socket: SocketKey::CUSTOM_0,
                })
                .is_done()
        );
        assert!(
            session
                .exec(crate::ops::ConnectSockets {
                    from_object: src_b,
                    from_socket: SocketKey::IMAGE,
                    to_object: channels,
                    to_socket: SocketKey::CUSTOM_1,
                })
                .is_done()
        );

        // Removing custom channel 0 drops wire on custom_0 and shifts custom_1 -> custom_0 in 1 undo step.
        assert!(
            session
                .exec(RemoveCustomChannel {
                    id: channels,
                    index: 0,
                })
                .is_done()
        );
        assert_eq!(session.document().connection_count(), 1);
        let (_, shifted) = session
            .document()
            .connection_to_input(channels, SocketKey::CUSTOM_0)
            .expect("shifted wire");
        assert_eq!(shifted.from_object, src_b);

        assert!(session.undo());
        assert_eq!(session.document().connection_count(), 2);
        assert_eq!(
            session
                .document()
                .connection_to_input(channels, SocketKey::CUSTOM_1)
                .unwrap()
                .1
                .from_object,
            src_b
        );
        assert!(session.redo());
        assert_eq!(session.document().connection_count(), 1);
        assert_eq!(
            session
                .document()
                .connection_to_input(channels, SocketKey::CUSTOM_0)
                .unwrap()
                .1
                .from_object,
            src_b
        );

        // Switching mode from Combine -> Separate via SetNode prunes incompatible Combine input wires.
        let Payload::Node(mut node) = session.document().object_payload(channels).unwrap() else {
            panic!();
        };
        node.params = NodeParams::Channels {
            mode: ChannelMode::Separate,
            custom_channels: vec!["Roughness".into()],
        };
        assert!(
            session
                .exec(SetNode {
                    id: channels,
                    node,
                    coalesce: false,
                })
                .is_done()
        );
        assert_eq!(session.document().connection_count(), 0);
        assert!(session.undo());
        assert_eq!(session.document().connection_count(), 1);
    }

    #[test]
    fn set_node_preserves_measured_height_across_coalesced_edits_and_undo() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Chroma Key".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ChromaKey)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add node");
        };

        assert!(session.set_node_measured_height(id, 540.0));

        let Payload::Node(mut node) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        if let NodeParams::ChromaKey {
            ref mut similarity, ..
        } = node.params
        {
            *similarity = 40.0;
        }
        assert!(
            session
                .exec(SetNode {
                    id,
                    node: node.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        let Payload::Node(after_first) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert!((after_first.height - 540.0).abs() < 1e-4);

        if let NodeParams::ChromaKey {
            ref mut similarity, ..
        } = node.params
        {
            *similarity = 57.7;
        }
        assert!(
            session
                .exec(SetNode {
                    id,
                    node,
                    coalesce: true,
                })
                .is_done()
        );
        let Payload::Node(after_second) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert!((after_second.height - 540.0).abs() < 1e-4);

        assert!(session.undo());
        let Payload::Node(undone) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert!((undone.height - 540.0).abs() < 1e-4);

        assert!(session.redo());
        let Payload::Node(redone) = session.document().object_payload(id).unwrap() else {
            panic!("node");
        };
        assert!((redone.height - 540.0).abs() < 1e-4);
    }

    #[test]
    fn blend_layer_reorder_and_remove_shift_wires_and_undo_cleanly() {
        use crate::data::{BlendLayer, BlendMode};
        use crate::ops::ConnectSockets;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut add_rgb = |name: &str| {
            let OpResult::Done(id) = session.exec(AddObject {
                name: name.into(),
                object: NewObject::Node(NodePayload::new(NodeKind::Color)),
                transform: Transform2D::IDENTITY,
                parent: None,
            }) else {
                panic!("add rgb");
            };
            id
        };
        let src_0 = add_rgb("S0");
        let src_1 = add_rgb("S1");
        let src_2 = add_rgb("S2");
        let OpResult::Done(mask_1) = session.exec(AddObject {
            name: "Mask1".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Value)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add val");
        };

        let mut blend_payload = NodePayload::new(NodeKind::BlendingEffect);
        blend_payload.params = NodeParams::BlendingEffect {
            layers: vec![
                BlendLayer {
                    name: "L0".into(),
                    mode: BlendMode::Normal,
                    opacity: 100.0,
                    visible: true,
                    collapsed: false,
                },
                BlendLayer {
                    name: "L1".into(),
                    mode: BlendMode::Multiply,
                    opacity: 75.0,
                    visible: true,
                    collapsed: false,
                },
                BlendLayer {
                    name: "L2".into(),
                    mode: BlendMode::Screen,
                    opacity: 50.0,
                    visible: true,
                    collapsed: false,
                },
            ],
        };
        let OpResult::Done(layers_id) = session.exec(AddObject {
            name: "Layers".into(),
            object: NewObject::Node(blend_payload),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add layers");
        };

        for (from_obj, from_sock, to_sock) in [
            (src_0, SocketKey::IMAGE, SocketKey::IMAGE_A),
            (src_1, SocketKey::IMAGE, SocketKey::IMAGE_B),
            (src_2, SocketKey::IMAGE, SocketKey::LAYER_2),
            (mask_1, SocketKey::VALUE, SocketKey::OPACITY),
        ] {
            assert!(
                session
                    .exec(ConnectSockets {
                        from_object: from_obj,
                        from_socket: from_sock,
                        to_object: layers_id,
                        to_socket: to_sock,
                    })
                    .is_done()
            );
        }

        // Move slot 0 -> slot 2 (bottom layer moves to top; slot 1 becomes bottom/Base)
        assert!(
            session
                .exec(ReorderBlendLayer {
                    id: layers_id,
                    from_index: 0,
                    to_index: 2,
                })
                .is_done()
        );
        let Payload::Node(after_up) = session.document().object_payload(layers_id).unwrap() else {
            panic!();
        };
        let NodeParams::BlendingEffect { layers } = &after_up.params else {
            panic!();
        };
        assert_eq!(layers[0].name, "L1");
        assert_eq!(layers[1].name, "L2");
        assert_eq!(layers[2].name, "L0");
        assert_eq!(
            session
                .document()
                .connection_to_input(layers_id, SocketKey::IMAGE_A)
                .unwrap()
                .1
                .from_object,
            src_1
        );
        assert_eq!(
            session
                .document()
                .connection_to_input(layers_id, SocketKey::IMAGE_B)
                .unwrap()
                .1
                .from_object,
            src_2
        );
        assert_eq!(
            session
                .document()
                .connection_to_input(layers_id, SocketKey::LAYER_2)
                .unwrap()
                .1
                .from_object,
            src_0
        );
        assert_eq!(
            session
                .document()
                .connection_to_input(layers_id, SocketKey::OPACITY_0)
                .unwrap()
                .1
                .from_object,
            mask_1
        );

        // Move slot 2 -> slot 0 (back down)
        assert!(
            session
                .exec(ReorderBlendLayer {
                    id: layers_id,
                    from_index: 2,
                    to_index: 0,
                })
                .is_done()
        );
        assert_eq!(
            session
                .document()
                .connection_to_input(layers_id, SocketKey::IMAGE_A)
                .unwrap()
                .1
                .from_object,
            src_0
        );
        assert_eq!(
            session
                .document()
                .connection_to_input(layers_id, SocketKey::OPACITY)
                .unwrap()
                .1
                .from_object,
            mask_1
        );

        // Remove slot 1 (drops src_1 and mask_1, shifts src_2 -> IMAGE_B)
        assert!(
            session
                .exec(RemoveBlendLayer {
                    id: layers_id,
                    index: 1,
                })
                .is_done()
        );
        assert_eq!(session.document().connection_count(), 2);
        assert_eq!(
            session
                .document()
                .connection_to_input(layers_id, SocketKey::IMAGE_B)
                .unwrap()
                .1
                .from_object,
            src_2
        );

        // Single undo restores slot 1 and its wires
        assert!(session.undo());
        assert_eq!(session.document().connection_count(), 4);
        assert_eq!(
            session
                .document()
                .connection_to_input(layers_id, SocketKey::OPACITY)
                .unwrap()
                .1
                .from_object,
            mask_1
        );

        // Cannot remove the last remaining layer
        assert!(
            session
                .exec(RemoveBlendLayer {
                    id: layers_id,
                    index: 0,
                })
                .is_done()
        );
        assert!(
            session
                .exec(RemoveBlendLayer {
                    id: layers_id,
                    index: 0,
                })
                .is_done()
        );
        assert!(
            !session
                .exec(RemoveBlendLayer {
                    id: layers_id,
                    index: 0,
                })
                .is_done()
        );
    }
}

/// Undoable update of an [`NodeKind::Ai`] node's cached output fields and optional image asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetAiNodeOutput {
    pub id: ObjectId,
    pub text: Option<String>,
    pub svg: Option<String>,
    pub any: Option<String>,
    pub image_bytes: Option<Vec<u8>>,
}

impl OneShot for SetAiNodeOutput {
    type Output = Option<crate::AssetId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::Node(n)) if matches!(n.params, NodeParams::Ai(_))
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<Option<crate::AssetId>> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Payload::Node(mut node) = before.clone() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let NodeParams::Ai(ref mut ai) = node.params else {
            return OpResult::Rejected(OpReject::PollFailed);
        };

        let staged_asset = self
            .image_bytes
            .as_deref()
            .filter(|b| !b.is_empty())
            .map(|b| session.document.stage_asset(b));

        if let Some(t) = self.text {
            ai.last_text = t;
        }
        if let Some(s) = self.svg {
            ai.last_svg = s;
        }
        if let Some(a) = self.any {
            ai.last_any = a;
        }
        if let Some(asset) = staged_asset {
            ai.last_image_asset = Some(asset);
        }

        let after = Payload::Node(node);
        if before == after {
            if let Some(asset) = staged_asset {
                session.document.release_asset(asset);
            }
            return OpResult::Done(staged_asset);
        }
        let replaced = session.document.replace_payload(self.id, after.clone());
        if let Some(asset) = staged_asset {
            // replace_payload retained the new payload's asset; release staging ref.
            session.document.release_asset(asset);
        }
        if !replaced {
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
        OpResult::Done(staged_asset)
    }
}

/// Persists the extracted OCR text onto a [`crate::data::NodeKind::ImageToText`] node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetOcrNodeOutput {
    pub id: ObjectId,
    pub text: String,
}

impl OneShot for SetOcrNodeOutput {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::Node(n)) if matches!(n.params, NodeParams::ImageToText(_))
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Payload::Node(mut node) = before.clone() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let NodeParams::ImageToText(ref mut ocr) = node.params else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if ocr.last_text == self.text {
            return OpResult::Done(());
        }
        ocr.last_text = self.text;
        let after = Payload::Node(node);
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
        OpResult::Done(())
    }
}

/// Undoable replacement of a [`Payload::Svg`] object's raw SVG bytes and intrinsic size.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceSvgBytes {
    pub id: ObjectId,
    pub bytes: Vec<u8>,
    pub width: f32,
    pub height: f32,
}

impl OneShot for ReplaceSvgBytes {
    type Output = Option<crate::AssetId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        !self.bytes.is_empty() && matches!(document.object_payload(self.id), Some(Payload::Svg(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<Option<crate::AssetId>> {
        if self.bytes.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Payload::Svg(mut svg) = before.clone() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let staged = session.document.stage_asset(&self.bytes);
        svg.asset = staged;
        svg.width = self.width.max(1.0);
        svg.height = self.height.max(1.0);
        let after = Payload::Svg(svg);
        if before == after {
            session.document.release_asset(staged);
            return OpResult::Done(Some(staged));
        }
        let replaced = session.document.replace_payload(self.id, after.clone());
        session.document.release_asset(staged);
        if !replaced {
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
        OpResult::Done(Some(staged))
    }
}

#[cfg(test)]
mod ai_target_tests {
    use super::*;
    use crate::math::Transform2D;
    use crate::ops::{AddObject, ConnectSockets, NewObject};
    use crate::{NodeKind, NodePayload, Rgba, SocketKey, Text};

    #[test]
    fn connected_text_targets_and_replace_svg_bytes_undo_redo() {
        let mut session = Session::new(crate::Vec2::new(800.0, 600.0));
        let OpResult::Done(ai_id) = session.exec(AddObject {
            name: "AI".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Ai)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ai");
        };
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "Label".into(),
            object: NewObject::Text(Text::new("This is wrong")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: ai_id,
                    from_socket: SocketKey::TEXT,
                    to_object: text_id,
                    to_socket: SocketKey::TEXT,
                })
                .is_done()
        );
        assert_eq!(session.document().connected_text_targets(ai_id), vec![text_id]);

        let svg_a = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>"#;
        let svg_b = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"></svg>"#;
        let OpResult::Done(svg_id) = session.exec(AddObject {
            name: "Icon".into(),
            object: NewObject::Svg {
                width: 10.0,
                height: 10.0,
                color: Rgba::BLACK,
                preserve_colors: true,
                bytes: svg_a.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add svg");
        };
        let Some(Payload::Svg(before_svg)) = session.document().object_payload(svg_id) else {
            panic!("svg payload");
        };

        assert!(
            session
                .exec(ReplaceSvgBytes {
                    id: svg_id,
                    bytes: svg_b.to_vec(),
                    width: 40.0,
                    height: 20.0,
                })
                .is_done()
        );
        let Some(Payload::Svg(after_svg)) = session.document().object_payload(svg_id) else {
            panic!("svg payload after");
        };
        assert_eq!((after_svg.width, after_svg.height), (40.0, 20.0));
        assert_ne!(after_svg.asset, before_svg.asset);

        assert!(session.undo());
        let Some(Payload::Svg(reverted)) = session.document().object_payload(svg_id) else {
            panic!("svg payload undo");
        };
        assert_eq!((reverted.width, reverted.height), (10.0, 10.0));
        assert_eq!(reverted.asset, before_svg.asset);

        assert!(session.redo());
        let Some(Payload::Svg(redone)) = session.document().object_payload(svg_id) else {
            panic!("svg payload redo");
        };
        assert_eq!((redone.width, redone.height), (40.0, 20.0));
        assert_eq!(redone.asset, after_svg.asset);
    }
}
