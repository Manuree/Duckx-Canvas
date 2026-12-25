//! `node.connect`, `node.rewire`, `node.move`, and `node.disconnect` (ROADMAP 2.7 / Phase 4).
//!
//! History stores the wires themselves. Evaluated image values are not recorded.

use crate::context::Context;
use crate::data::{Document, NodePayload, Payload, SocketDir, SocketKey, WireSplice};
use crate::math::Transform2D;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;
use crate::{ConnectionId, ObjectId};

fn note_group_edit(
    document: &Document,
    before: Option<(ObjectId, Payload)>,
    deltas: &mut Vec<ObjectDelta>,
) {
    let Some((id, before)) = before else {
        return;
    };
    let Some(after) = document.object_payload(id) else {
        return;
    };
    if before != after {
        deltas.push(ObjectDelta::Payload { id, before, after });
    }
}

fn group_before_connect(
    document: &Document,
    from: ObjectId,
    to: ObjectId,
) -> Option<(ObjectId, Payload)> {
    let group = document.crossing_out_of_group(from, to)?;
    Some((group, document.object_payload(group)?))
}

/// Connects one output socket to one input socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectSockets {
    pub from_object: ObjectId,
    pub from_socket: SocketKey,
    pub to_object: ObjectId,
    pub to_socket: SocketKey,
}

impl OneShot for ConnectSockets {
    type Output = ConnectionId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        document.can_connect(
            self.from_object,
            self.from_socket,
            self.to_object,
            self.to_socket,
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<ConnectionId> {
        let before = group_before_connect(&session.document, self.from_object, self.to_object);
        let id = match session.document.connect(
            self.from_object,
            self.from_socket,
            self.to_object,
            self.to_socket,
        ) {
            Ok(id) => id,
            Err(_) => return OpResult::Rejected(crate::ops::OpReject::PollFailed),
        };
        let connection = session.document.connection(id).expect("connection is live");
        let mut deltas = Vec::new();
        let group = before.as_ref().map(|(group, _)| *group);
        note_group_edit(&session.document, before, &mut deltas);
        deltas.push(ObjectDelta::Connect { id, connection });
        if let Some(group) = group {
            deltas.extend(crate::ops::group::install_group_interface(
                &mut session.document,
                group,
            ));
        }
        session.commit(CommittedEdit::Connect, deltas);
        OpResult::Done(id)
    }
}

/// Atomically replaces any existing single-input wire on `(to_object, to_socket)`
/// and connects `(from_object, from_socket)` in one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RewireSocket {
    pub from_object: ObjectId,
    pub from_socket: SocketKey,
    pub to_object: ObjectId,
    pub to_socket: SocketKey,
}

impl OneShot for RewireSocket {
    type Output = ConnectionId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        if document
            .get_socket(self.from_object, self.from_socket, SocketDir::Out)
            .is_none()
        {
            return false;
        }
        if document
            .get_socket(self.to_object, self.to_socket, SocketDir::In)
            .is_none()
        {
            return false;
        }
        if !document.sockets_compatible_for_link(
            self.from_object,
            self.from_socket,
            self.to_object,
            self.to_socket,
        ) {
            return false;
        }
        if self.from_object == self.to_object {
            return false;
        }
        // Check cycle on a simulated connection (cycle check only follows wires).
        document
            .compatible_inputs(self.from_object, self.from_socket, self.to_object)
            .iter()
            .any(|def| def.key == self.to_socket)
    }

    fn execute(self, session: &mut Session) -> OpResult<ConnectionId> {
        let mut deltas = Vec::new();
        let is_multi = session
            .document
            .get_socket(self.to_object, self.to_socket, SocketDir::In)
            .is_some_and(|def| def.multi);
        if !is_multi
            && let Some((old_id, old_conn)) = session
                .document
                .connection_to_input(self.to_object, self.to_socket)
        {
            if old_conn.from_object == self.from_object && old_conn.from_socket == self.from_socket
            {
                return OpResult::Done(old_id);
            }
            if session.document.disconnect(old_id) {
                deltas.push(ObjectDelta::Disconnect {
                    id: old_id,
                    connection: old_conn,
                });
            }
        }
        let before = group_before_connect(&session.document, self.from_object, self.to_object);
        let id = match session.document.connect(
            self.from_object,
            self.from_socket,
            self.to_object,
            self.to_socket,
        ) {
            Ok(id) => id,
            Err(_) => {
                // Restore disconnected wire if connect unexpectedly failed.
                for delta in deltas {
                    if let ObjectDelta::Disconnect { id, connection } = delta {
                        session.document.restore_connection(id, connection);
                    }
                }
                return OpResult::Rejected(crate::ops::OpReject::PollFailed);
            }
        };
        let connection = session.document.connection(id).expect("connection is live");
        let group = before.as_ref().map(|(group, _)| *group);
        note_group_edit(&session.document, before, &mut deltas);
        deltas.push(ObjectDelta::Connect { id, connection });
        if let Some(group) = group {
            deltas.extend(crate::ops::group::install_group_interface(
                &mut session.document,
                group,
            ));
        }
        session.commit(CommittedEdit::Connect, deltas);
        OpResult::Done(id)
    }
}

/// Lifts `connection` off its input and lands it on `(to_object, to_socket)`.
///
/// One undo step removes the grabbed wire, drops a single occupant of the
/// destination when that input is not multi, then connects the same source.
/// The same socket is a no-op. The grabbed wire is removed before the cycle
/// check so another input on the same node is not a false cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoveConnection {
    pub connection: ConnectionId,
    pub to_object: ObjectId,
    pub to_socket: SocketKey,
}

impl OneShot for MoveConnection {
    type Output = ConnectionId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        document.connection(self.connection).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<ConnectionId> {
        let Some(grabbed) = session.document.connection(self.connection) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if grabbed.to_object == self.to_object && grabbed.to_socket == self.to_socket {
            return OpResult::Done(self.connection);
        }
        if session
            .document
            .get_socket(grabbed.from_object, grabbed.from_socket, SocketDir::Out)
            .is_none()
        {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let Some(to_def) =
            session
                .document
                .get_socket(self.to_object, self.to_socket, SocketDir::In)
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if !session.document.sockets_compatible_for_link(
            grabbed.from_object,
            grabbed.from_socket,
            self.to_object,
            self.to_socket,
        ) {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        if !session.document.disconnect(self.connection) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let mut restored = vec![(self.connection, grabbed)];
        let mut deltas = vec![ObjectDelta::Disconnect {
            id: self.connection,
            connection: grabbed,
        }];
        if !to_def.multi
            && let Some((old_id, old_conn)) = session
                .document
                .connection_to_input(self.to_object, self.to_socket)
            && session.document.disconnect(old_id)
        {
            restored.push((old_id, old_conn));
            deltas.push(ObjectDelta::Disconnect {
                id: old_id,
                connection: old_conn,
            });
        }
        let before = group_before_connect(&session.document, grabbed.from_object, self.to_object);
        let id = match session.document.connect(
            grabbed.from_object,
            grabbed.from_socket,
            self.to_object,
            self.to_socket,
        ) {
            Ok(id) => id,
            Err(_) => {
                for (id, connection) in restored.into_iter().rev() {
                    session.document.restore_connection(id, connection);
                }
                return OpResult::Rejected(OpReject::PollFailed);
            }
        };
        let connection = session.document.connection(id).expect("connection is live");
        let group = before.as_ref().map(|(group, _)| *group);
        note_group_edit(&session.document, before, &mut deltas);
        deltas.push(ObjectDelta::Connect { id, connection });
        if let Some(group) = group {
            deltas.extend(crate::ops::group::install_group_interface(
                &mut session.document,
                group,
            ));
        }
        session.commit(CommittedEdit::Connect, deltas);
        OpResult::Done(id)
    }
}

/// Lifts `connection` off its output and lands it on `(from_object, from_socket)`.
///
/// The input end stays put. The same socket is a no-op. The grabbed wire is
/// removed before the new connection is checked, so the move is not a false cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoveConnectionSource {
    pub connection: ConnectionId,
    pub from_object: ObjectId,
    pub from_socket: SocketKey,
}

impl OneShot for MoveConnectionSource {
    type Output = ConnectionId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        document.connection(self.connection).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<ConnectionId> {
        let Some(grabbed) = session.document.connection(self.connection) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if grabbed.from_object == self.from_object && grabbed.from_socket == self.from_socket {
            return OpResult::Done(self.connection);
        }
        if session
            .document
            .get_socket(self.from_object, self.from_socket, SocketDir::Out)
            .is_none()
        {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        if session
            .document
            .get_socket(grabbed.to_object, grabbed.to_socket, SocketDir::In)
            .is_none()
        {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        if !session.document.sockets_compatible_for_link(
            self.from_object,
            self.from_socket,
            grabbed.to_object,
            grabbed.to_socket,
        ) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        if !session.document.disconnect(self.connection) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let before = group_before_connect(&session.document, self.from_object, grabbed.to_object);
        let id = match session.document.connect(
            self.from_object,
            self.from_socket,
            grabbed.to_object,
            grabbed.to_socket,
        ) {
            Ok(id) => id,
            Err(_) => {
                session
                    .document
                    .restore_connection(self.connection, grabbed);
                return OpResult::Rejected(OpReject::PollFailed);
            }
        };
        let connection = session.document.connection(id).expect("connection is live");
        let mut deltas = vec![ObjectDelta::Disconnect {
            id: self.connection,
            connection: grabbed,
        }];
        let group = before.as_ref().map(|(group, _)| *group);
        note_group_edit(&session.document, before, &mut deltas);
        deltas.push(ObjectDelta::Connect { id, connection });
        if let Some(group) = group {
            deltas.extend(crate::ops::group::install_group_interface(
                &mut session.document,
                group,
            ));
        }
        session.commit(CommittedEdit::Connect, deltas);
        OpResult::Done(id)
    }
}

/// Disconnects `connection_id` and reconnects its ends through `node_id` using `splice`.
///
/// Shared by [`PlaceNodeOnWire`] and drag-onto-wire translate confirmation so both paths
/// produce identical wiring and undo deltas.
pub(crate) fn splice_node_into_wire(
    document: &mut Document,
    node_id: ObjectId,
    connection_id: ConnectionId,
    splice: WireSplice,
    deltas: &mut Vec<ObjectDelta>,
) -> bool {
    let Some(old) = document.connection(connection_id) else {
        return false;
    };
    if !document.disconnect(connection_id) {
        return false;
    }
    deltas.push(ObjectDelta::Disconnect {
        id: connection_id,
        connection: old,
    });
    if let Some(in_key) = splice.input
        && document.can_connect(old.from_object, old.from_socket, node_id, in_key)
        && let Ok(cid) = document.connect(old.from_object, old.from_socket, node_id, in_key)
        && let Some(connection) = document.connection(cid)
    {
        deltas.push(ObjectDelta::Connect {
            id: cid,
            connection,
        });
    }
    if let Some(out_key) = splice.output
        && document.can_connect(node_id, out_key, old.to_object, old.to_socket)
    {
        let before = group_before_connect(document, node_id, old.to_object);
        if let Ok(cid) = document.connect(node_id, out_key, old.to_object, old.to_socket)
            && let Some(connection) = document.connection(cid)
        {
            note_group_edit(document, before, deltas);
            deltas.push(ObjectDelta::Connect {
                id: cid,
                connection,
            });
        }
    }
    true
}

/// Places a node on an existing wire and reconnects every compatible side.
///
/// The original wire is removed. The source feeds an input of its type, and
/// an output of that same type feeds the old target when the target accepts
/// it. A side with no such socket is left loose. Undo removes the node and
/// restores the wire.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceNodeOnWire {
    pub name: String,
    pub node: NodePayload,
    pub transform: Transform2D,
    pub connection: ConnectionId,
}

impl OneShot for PlaceNodeOnWire {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        document.connection(self.connection).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        let Some(old) = session.document.connection(self.connection) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let splice = session.document.wire_splice(old, &self.node.params);
        let id = match session
            .document
            .add_node(self.name, self.node, self.transform, None)
        {
            Ok(id) => id,
            Err(err) => return OpResult::Rejected(OpReject::Document(err)),
        };
        let Some(state) = session.document.snapshot(id) else {
            session.document.remove_object(id);
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut deltas = vec![ObjectDelta::Add { id, state }];
        if !splice_node_into_wire(
            &mut session.document,
            id,
            self.connection,
            splice,
            &mut deltas,
        ) {
            session.document.remove_object(id);
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.select_only(id);
        session.commit(CommittedEdit::ObjectAdd, deltas);
        OpResult::Done(id)
    }
}

/// Removes one connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisconnectSockets {
    pub connection: ConnectionId,
}

impl OneShot for DisconnectSockets {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        document.connection(self.connection).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(connection) = session.document.connection(self.connection) else {
            return OpResult::Rejected(crate::ops::OpReject::PollFailed);
        };
        let id = self.connection;
        if !session.document.disconnect(id) {
            return OpResult::Rejected(crate::ops::OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Disconnect,
            vec![ObjectDelta::Disconnect { id, connection }],
        );
        OpResult::Done(())
    }
}

/// Removes a [`crate::data::NodeKind::Reroute`] hub and reconnects its single
/// incoming wire directly to every outgoing target in one atomic undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DissolveReroute {
    pub id: ObjectId,
}

impl OneShot for DissolveReroute {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        document.is_reroute(self.id)
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        if !session.document.is_reroute(self.id) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let in_conn = session
            .document
            .connection_to_input(self.id, SocketKey::INPUT);
        let out_conns = session.document.connections_from(self.id);
        let Some(state) = session.document.snapshot(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut deltas = Vec::new();
        if let Some((cid, connection)) = in_conn {
            if session.document.disconnect(cid) {
                deltas.push(ObjectDelta::Disconnect { id: cid, connection });
            }
        }
        for (cid, connection) in &out_conns {
            if session.document.disconnect(*cid) {
                deltas.push(ObjectDelta::Disconnect {
                    id: *cid,
                    connection: *connection,
                });
            }
        }
        deltas.push(ObjectDelta::Remove { id: self.id, state });
        session.document.remove_object(self.id);
        session.context.selection_mut().deselect(self.id);

        if let Some((_, incoming)) = in_conn {
            for (_, outgoing) in &out_conns {
                if session.document.can_connect(
                    incoming.from_object,
                    incoming.from_socket,
                    outgoing.to_object,
                    outgoing.to_socket,
                ) && let Ok(new_cid) = session.document.connect(
                    incoming.from_object,
                    incoming.from_socket,
                    outgoing.to_object,
                    outgoing.to_socket,
                ) && let Some(new_conn) = session.document.connection(new_cid)
                {
                    deltas.push(ObjectDelta::Connect {
                        id: new_cid,
                        connection: new_conn,
                    });
                }
            }
        }
        session.commit(CommittedEdit::ObjectDelete, deltas);
        OpResult::Done(())
    }
}

/// One group of wires sharing the same `(from_object, from_socket)` to bundle through a new Reroute.
#[derive(Clone, Debug, PartialEq)]
pub struct RerouteBundleSpec {
    pub connections: Vec<ConnectionId>,
    /// World-space center point for the created Reroute dot.
    pub position: crate::math::Vec2,
    pub parent: Option<ObjectId>,
}

/// Creates one [`crate::data::NodeKind::Reroute`] per bundle, disconnecting every wire in the
/// bundle and routing `(from_object, from_socket) -> Reroute.input` and
/// `Reroute.output -> each target` in a single atomic undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct SpliceReroutesOnWires {
    pub bundles: Vec<RerouteBundleSpec>,
}

impl SpliceReroutesOnWires {
    fn collect_live_bundles(
        &self,
        document: &Document,
    ) -> Vec<(
        ObjectId,
        SocketKey,
        Vec<(ConnectionId, crate::data::Connection)>,
        crate::math::Vec2,
        Option<ObjectId>,
    )> {
        let mut seen = std::collections::HashSet::new();
        let mut resolved = Vec::new();
        for bundle in &self.bundles {
            let mut wires = Vec::new();
            let mut source: Option<(ObjectId, SocketKey)> = None;
            let mut valid = true;
            for &cid in &bundle.connections {
                if !seen.insert(cid) {
                    continue;
                }
                let Some(conn) = document.connection(cid) else {
                    continue;
                };
                match source {
                    None => source = Some((conn.from_object, conn.from_socket)),
                    Some(expected) if expected == (conn.from_object, conn.from_socket) => {}
                    Some(_) => {
                        valid = false;
                        break;
                    }
                }
                wires.push((cid, conn));
            }
            if !valid {
                return Vec::new();
            }
            if let Some((from_object, from_socket)) = source
                && !wires.is_empty()
            {
                resolved.push((from_object, from_socket, wires, bundle.position, bundle.parent));
            }
        }
        resolved
    }
}

impl OneShot for SpliceReroutesOnWires {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        !self.bundles.is_empty() && !self.collect_live_bundles(document).is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let live_bundles = self.collect_live_bundles(&session.document);
        if live_bundles.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let mut deltas = Vec::new();
        let mut created = Vec::with_capacity(live_bundles.len());
        for (from_object, from_socket, wires, pos, parent) in live_bundles {
            for &(cid, connection) in &wires {
                if session.document.disconnect(cid) {
                    deltas.push(ObjectDelta::Disconnect {
                        id: cid,
                        connection,
                    });
                }
            }
            let node = NodePayload::new(crate::data::NodeKind::Reroute);
            let translation = crate::math::Vec2::new(pos.x - node.width * 0.5, pos.y - node.height * 0.5);
            let Ok(id) = session.document.add_node(
                crate::data::NodeKind::Reroute.default_title(),
                node,
                Transform2D {
                    translation,
                    ..Transform2D::IDENTITY
                },
                parent,
            ) else {
                continue;
            };
            let Some(state) = session.document.snapshot(id) else {
                session.document.remove_object(id);
                continue;
            };
            deltas.push(ObjectDelta::Add { id, state });

            let before_in = group_before_connect(&session.document, from_object, id);
            if session
                .document
                .can_connect(from_object, from_socket, id, SocketKey::INPUT)
                && let Ok(cid) =
                    session
                        .document
                        .connect(from_object, from_socket, id, SocketKey::INPUT)
                && let Some(connection) = session.document.connection(cid)
            {
                let group = before_in.as_ref().map(|(g, _)| *g);
                note_group_edit(&session.document, before_in, &mut deltas);
                deltas.push(ObjectDelta::Connect {
                    id: cid,
                    connection,
                });
                if let Some(group) = group {
                    deltas.extend(crate::ops::group::install_group_interface(
                        &mut session.document,
                        group,
                    ));
                }
            }

            for &(_, old_conn) in &wires {
                let before_out = group_before_connect(&session.document, id, old_conn.to_object);
                if session.document.can_connect(
                    id,
                    SocketKey::OUTPUT,
                    old_conn.to_object,
                    old_conn.to_socket,
                ) && let Ok(cid) = session.document.connect(
                    id,
                    SocketKey::OUTPUT,
                    old_conn.to_object,
                    old_conn.to_socket,
                ) && let Some(connection) = session.document.connection(cid)
                {
                    let group = before_out.as_ref().map(|(g, _)| *g);
                    note_group_edit(&session.document, before_out, &mut deltas);
                    deltas.push(ObjectDelta::Connect {
                        id: cid,
                        connection,
                    });
                    if let Some(group) = group {
                        deltas.extend(crate::ops::group::install_group_interface(
                            &mut session.document,
                            group,
                        ));
                    }
                }
            }
            created.push(id);
        }
        if created.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.select_set(created.iter().copied());
        session.commit(CommittedEdit::ObjectAdd, deltas);
        OpResult::Done(created)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{NodeKind, NodePayload};
    use crate::math::Transform2D;
    use crate::ops::{AddObject, NewObject, OpResult};
    use crate::session::Session;

    fn add_image(session: &mut Session, name: &str, bytes: &[u8]) -> ObjectId {
        match session.exec(AddObject {
            name: name.to_string(),
            object: NewObject::Image {
                width: 4.0,
                height: 4.0,
                bytes: bytes.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add image failed: {reason:?}"),
        }
    }

    fn add_node(session: &mut Session, kind: NodeKind) -> ObjectId {
        match session.exec(AddObject {
            name: kind.default_title().to_string(),
            object: NewObject::Node(NodePayload::new(kind)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add node failed: {reason:?}"),
        }
    }

    fn connect(session: &mut Session, from: ObjectId, to: ObjectId) -> ConnectionId {
        match session.exec(ConnectSockets {
            from_object: from,
            from_socket: SocketKey::IMAGE,
            to_object: to,
            to_socket: SocketKey::IMAGE,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("connect failed: {reason:?}"),
        }
    }

    #[test]
    fn undo_connect_and_rewire_restores_wires() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let a = add_image(&mut session, "a", b"asset-a");
        let b = add_image(&mut session, "b", b"asset-b");
        let out = add_node(&mut session, NodeKind::ImageOutput);

        let w1 = connect(&mut session, a, out);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Connect));

        let OpResult::Done(w2) = session.exec(RewireSocket {
            from_object: b,
            from_socket: SocketKey::IMAGE,
            to_object: out,
            to_socket: SocketKey::IMAGE,
        }) else {
            panic!("rewire");
        };
        assert!(session.document().connection(w1).is_none());
        assert_eq!(
            session.document().connection(w2).map(|c| c.from_object),
            Some(b)
        );

        assert!(session.undo());
        assert_eq!(
            session.document().connection(w1).map(|c| c.from_object),
            Some(a)
        );
        assert!(session.document().connection(w2).is_none());

        assert!(session.redo());
        assert!(session.document().connection(w1).is_none());
        assert_eq!(
            session.document().connection(w2).map(|c| c.from_object),
            Some(b)
        );
    }

    #[test]
    fn move_connection_retargets_either_end_and_undoes_in_one_step() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let math = add_node(&mut session, NodeKind::Math);
        let other = add_node(&mut session, NodeKind::Math);
        let wire = match session.exec(ConnectSockets {
            from_object: image,
            from_socket: SocketKey::WIDTH,
            to_object: math,
            to_socket: SocketKey::A,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("connect failed: {reason:?}"),
        };
        let steps = session.history().len();

        let OpResult::Done(moved_in) = session.exec(MoveConnection {
            connection: wire,
            to_object: math,
            to_socket: SocketKey::B,
        }) else {
            panic!("move input");
        };
        assert_eq!(session.history().len(), steps + 1);
        assert!(session.document().connection(wire).is_none());
        assert_eq!(
            session.document().connection(moved_in).map(|c| c.to_socket),
            Some(SocketKey::B)
        );

        let OpResult::Done(moved_out) = session.exec(MoveConnectionSource {
            connection: moved_in,
            from_object: image,
            from_socket: SocketKey::HEIGHT,
        }) else {
            panic!("move output");
        };
        assert_eq!(
            session.document().connection(moved_out).map(|c| (
                c.from_socket,
                c.to_object,
                c.to_socket
            )),
            Some((SocketKey::HEIGHT, math, SocketKey::B))
        );

        assert!(session.undo());
        assert_eq!(
            session
                .document()
                .connection(moved_in)
                .map(|c| c.from_socket),
            Some(SocketKey::WIDTH)
        );
        assert!(session.undo());
        assert_eq!(
            session.document().connection(wire).map(|c| c.to_socket),
            Some(SocketKey::A)
        );

        let OpResult::Done(same) = session.exec(MoveConnection {
            connection: wire,
            to_object: math,
            to_socket: SocketKey::A,
        }) else {
            panic!("same socket");
        };
        assert_eq!(same, wire);
        assert_eq!(session.history().len(), steps);

        assert!(
            !session
                .exec(MoveConnection {
                    connection: wire,
                    to_object: other,
                    to_socket: SocketKey::RESULT,
                })
                .is_done()
        );
        assert!(session.document().connection(wire).is_some());
    }

    #[test]
    fn undo_past_a_reused_slot_restores_the_deleted_object_and_wire() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let a = add_image(&mut session, "a", b"asset-a");
        let b = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, a, b);
        session.select_only(a);
        assert!(session.exec(crate::ops::DeleteObjects).is_done());

        let c = add_image(&mut session, "c", b"asset-c");
        let reused_wire = connect(&mut session, c, b);
        assert_eq!(c.index(), a.index());
        assert_eq!(reused_wire.index(), wire.index());

        assert!(session.undo());
        assert!(session.undo());
        assert!(session.undo());
        assert!(session.document().object(a).is_some());
        assert!(session.document().object(c).is_none());
        assert_eq!(
            session
                .document()
                .connection(wire)
                .map(|connection| connection.from_object),
            Some(a)
        );

        assert!(session.redo());
        assert!(session.redo());
        assert!(session.redo());
        assert!(session.document().object(a).is_none());
        assert!(session.document().object(c).is_some());
        assert_eq!(
            session
                .document()
                .connection(reused_wire)
                .map(|connection| connection.from_object),
            Some(c)
        );
    }

    #[test]
    fn undo_delete_brings_the_wire_back() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let a = add_image(&mut session, "a", b"asset-a");
        let b = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, a, b);
        session.select_only(b);
        assert!(session.exec(crate::ops::DeleteObjects).is_done());
        assert!(session.document().connection(wire).is_none());
        assert!(session.undo());
        assert_eq!(
            session
                .document()
                .connection(wire)
                .map(|connection| connection.to_object),
            Some(b)
        );
    }

    fn place_on(
        session: &mut Session,
        kind: NodeKind,
        connection: ConnectionId,
    ) -> OpResult<ObjectId> {
        let node = NodePayload::new(kind);
        session.exec(PlaceNodeOnWire {
            name: kind.default_title().to_string(),
            node,
            transform: Transform2D::IDENTITY,
            connection,
        })
    }

    fn has_wire(
        session: &Session,
        from: ObjectId,
        from_socket: SocketKey,
        to: ObjectId,
        to_socket: SocketKey,
    ) -> bool {
        session
            .document()
            .iter_connections()
            .any(|(_, connection)| {
                connection.from_object == from
                    && connection.from_socket == from_socket
                    && connection.to_object == to
                    && connection.to_socket == to_socket
            })
    }

    #[test]
    fn placing_on_a_wire_splices_both_sides_in_one_undo_step() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let output = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, image, output);
        let steps = session.history().len();

        let OpResult::Done(invert) = place_on(&mut session, NodeKind::Invert, wire) else {
            panic!("splice");
        };
        assert_eq!(session.history().len(), steps + 1);
        assert_eq!(session.selection().active(), Some(invert));
        assert!(session.document().connection(wire).is_none());
        assert!(has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            invert,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            invert,
            SocketKey::IMAGE,
            output,
            SocketKey::IMAGE
        ));
        assert_eq!(session.document().connection_count(), 2);

        assert!(session.undo());
        assert!(session.document().object(invert).is_none());
        assert_eq!(
            session
                .document()
                .connection(wire)
                .map(|connection| (connection.from_object, connection.to_object)),
            Some((image, output))
        );
        assert_eq!(session.document().connection_count(), 1);

        assert!(session.redo());
        assert!(session.document().object(invert).is_some());
        assert!(session.document().connection(wire).is_none());
        assert!(has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            invert,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            invert,
            SocketKey::IMAGE,
            output,
            SocketKey::IMAGE
        ));
    }

    #[test]
    fn placing_on_a_wire_connects_only_the_compatible_side() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let blank = add_node(&mut session, NodeKind::Blank);
        let math = add_node(&mut session, NodeKind::Math);
        let OpResult::Done(wire) = session.exec(ConnectSockets {
            from_object: blank,
            from_socket: SocketKey::HEIGHT,
            to_object: math,
            to_socket: SocketKey::A,
        }) else {
            panic!("connect");
        };

        let OpResult::Done(value) = place_on(&mut session, NodeKind::Value, wire) else {
            panic!("place value");
        };
        assert!(session.document().connections_from(blank).is_empty());
        assert!(has_wire(
            &session,
            value,
            SocketKey::VALUE,
            math,
            SocketKey::A
        ));
        assert_eq!(session.document().connection_count(), 1);

        let sum = add_node(&mut session, NodeKind::Sum);
        let OpResult::Done(num_wire) = session.exec(ConnectSockets {
            from_object: value,
            from_socket: SocketKey::VALUE,
            to_object: sum,
            to_socket: SocketKey::VALUES,
        }) else {
            panic!("connect");
        };
        let OpResult::Done(sink) = place_on(&mut session, NodeKind::Output, num_wire) else {
            panic!("place output");
        };
        assert!(has_wire(
            &session,
            value,
            SocketKey::VALUE,
            sink,
            SocketKey::INPUT
        ));
        assert!(session.document().connections_to(sum).is_empty());
        assert!(session.document().connections_from(sink).is_empty());
    }

    #[test]
    fn placing_an_incompatible_node_on_a_wire_drops_the_wire() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let output = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, image, output);
        let steps = session.history().len();

        let OpResult::Done(math) = place_on(&mut session, NodeKind::Value, wire) else {
            panic!("place");
        };
        assert_eq!(session.history().len(), steps + 1);
        assert_eq!(session.document().connection_count(), 0);
        assert!(session.document().object(math).is_some());

        assert!(session.undo());
        assert!(session.document().object(math).is_none());
        assert!(session.document().connection(wire).is_some());
    }

    #[test]
    fn placing_on_a_wire_prefers_the_socket_with_the_same_name() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let source = add_node(&mut session, NodeKind::Blank);
        let target = add_node(&mut session, NodeKind::Blank);
        let OpResult::Done(wire) = session.exec(ConnectSockets {
            from_object: source,
            from_socket: SocketKey::HEIGHT,
            to_object: target,
            to_socket: SocketKey::HEIGHT,
        }) else {
            panic!("connect");
        };
        let OpResult::Done(mid) = place_on(&mut session, NodeKind::Blank, wire) else {
            panic!("place");
        };
        assert!(has_wire(
            &session,
            source,
            SocketKey::HEIGHT,
            mid,
            SocketKey::HEIGHT
        ));
        assert!(has_wire(
            &session,
            mid,
            SocketKey::HEIGHT,
            target,
            SocketKey::HEIGHT
        ));
        assert!(!has_wire(
            &session,
            source,
            SocketKey::HEIGHT,
            mid,
            SocketKey::WIDTH
        ));
    }

    #[test]
    fn placing_on_an_image_wire_uses_the_first_image_input() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let output = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, image, output);
        let OpResult::Done(mix) = place_on(&mut session, NodeKind::Mix, wire) else {
            panic!("place");
        };
        assert!(has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            mix,
            SocketKey::IMAGE_A
        ));
        assert!(has_wire(
            &session,
            mix,
            SocketKey::IMAGE,
            output,
            SocketKey::IMAGE
        ));
        assert!(!has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            mix,
            SocketKey::IMAGE_B
        ));
    }

    #[test]
    fn placing_layers_on_an_image_wire_connects_to_layer_1_and_keeps_ui_order() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let output = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, image, output);

        let OpResult::Done(layers) = place_on(&mut session, NodeKind::BlendingEffect, wire) else {
            panic!("place layers");
        };
        assert!(has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            layers,
            SocketKey::IMAGE_A
        ));
        assert!(has_wire(
            &session,
            layers,
            SocketKey::IMAGE,
            output,
            SocketKey::IMAGE
        ));
        assert!(!has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            layers,
            SocketKey::IMAGE_B
        ));

        let defs = session.document().object_sockets(layers);
        let pos_b = defs
            .iter()
            .position(|d| d.dir == SocketDir::In && d.key == SocketKey::IMAGE_B)
            .expect("Layer 2 input");
        let pos_a = defs
            .iter()
            .position(|d| d.dir == SocketDir::In && d.key == SocketKey::IMAGE_A)
            .expect("Layer 1 input");
        assert!(pos_b < pos_a, "UI socket order keeps Layer 2 above Layer 1");
    }

    #[test]
    fn placing_layers_on_an_image_b_wire_still_connects_to_layer_1() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let mix = add_node(&mut session, NodeKind::Mix);
        let OpResult::Done(wire) = session.exec(ConnectSockets {
            from_object: image,
            from_socket: SocketKey::IMAGE,
            to_object: mix,
            to_socket: SocketKey::IMAGE_B,
        }) else {
            panic!("connect image_b");
        };

        let OpResult::Done(layers) = place_on(&mut session, NodeKind::BlendingEffect, wire) else {
            panic!("place layers");
        };
        assert!(has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            layers,
            SocketKey::IMAGE_A
        ));
        assert!(has_wire(
            &session,
            layers,
            SocketKey::IMAGE,
            mix,
            SocketKey::IMAGE_B
        ));
        assert!(!has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            layers,
            SocketKey::IMAGE_B
        ));
    }

    #[test]
    fn placing_on_an_image_to_mask_keeps_the_image_feeding_the_mask() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let mix = add_node(&mut session, NodeKind::Mix);
        let OpResult::Done(wire) = session.exec(ConnectSockets {
            from_object: image,
            from_socket: SocketKey::IMAGE,
            to_object: mix,
            to_socket: SocketKey::FACTOR,
        }) else {
            panic!("connect rgba to factor");
        };
        let steps = session.history().len();

        let OpResult::Done(filters) = place_on(&mut session, NodeKind::Filters, wire) else {
            panic!("place");
        };
        assert_eq!(session.history().len(), steps + 1);
        assert!(session.document().connection(wire).is_none());
        assert!(has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            filters,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            filters,
            SocketKey::IMAGE,
            mix,
            SocketKey::FACTOR
        ));
        assert_eq!(session.document().connection_count(), 2);

        assert!(session.undo());
        assert!(session.document().object(filters).is_none());
        assert_eq!(
            session.document().connection(wire).map(|connection| (
                connection.from_object,
                connection.from_socket,
                connection.to_object,
                connection.to_socket
            )),
            Some((image, SocketKey::IMAGE, mix, SocketKey::FACTOR))
        );
    }

    #[test]
    fn placing_on_an_image_to_mask_prefers_the_image_output_over_width() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let mix = add_node(&mut session, NodeKind::Mix);
        let OpResult::Done(wire) = session.exec(ConnectSockets {
            from_object: image,
            from_socket: SocketKey::IMAGE,
            to_object: mix,
            to_socket: SocketKey::FACTOR,
        }) else {
            panic!("connect rgba to factor");
        };

        let OpResult::Done(output) = place_on(&mut session, NodeKind::ImageOutput, wire) else {
            panic!("place");
        };
        assert!(has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            output,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            output,
            SocketKey::IMAGE,
            mix,
            SocketKey::FACTOR
        ));
        assert!(!has_wire(
            &session,
            output,
            SocketKey::WIDTH,
            mix,
            SocketKey::FACTOR
        ));
    }

    #[test]
    fn placing_on_a_number_to_mask_keeps_the_number() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let value = add_node(&mut session, NodeKind::Value);
        let mix = add_node(&mut session, NodeKind::Mix);
        let OpResult::Done(wire) = session.exec(ConnectSockets {
            from_object: value,
            from_socket: SocketKey::VALUE,
            to_object: mix,
            to_socket: SocketKey::FACTOR,
        }) else {
            panic!("connect number to factor");
        };

        let OpResult::Done(blank) = place_on(&mut session, NodeKind::Blank, wire) else {
            panic!("place");
        };
        assert!(has_wire(
            &session,
            value,
            SocketKey::VALUE,
            blank,
            SocketKey::WIDTH
        ));
        assert!(has_wire(
            &session,
            blank,
            SocketKey::WIDTH,
            mix,
            SocketKey::FACTOR
        ));
        assert!(!has_wire(
            &session,
            blank,
            SocketKey::IMAGE,
            mix,
            SocketKey::FACTOR
        ));
    }

    #[test]
    fn placing_on_a_missing_wire_changes_nothing() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let output = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, image, output);
        assert!(
            session
                .exec(DisconnectSockets { connection: wire })
                .is_done()
        );
        let steps = session.history().len();
        let objects = session.document().object_count();

        assert!(matches!(
            place_on(&mut session, NodeKind::Invert, wire),
            OpResult::Rejected(_)
        ));
        assert_eq!(session.history().len(), steps);
        assert_eq!(session.document().object_count(), objects);
        assert_eq!(session.document().connection_count(), 0);
    }

    #[test]
    fn dragging_node_onto_wire_splices_both_sides_in_one_undo_step() {
        use crate::math::Vec2;
        use crate::ops::HandleKeys;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let output = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, image, output);
        let mix = add_node(&mut session, NodeKind::Mix);
        let initial_translation = session
            .document()
            .object(mix)
            .unwrap()
            .transform()
            .translation;

        session.select_only(mix);
        let steps = session.history().len();
        assert!(session.invoke_translate(Vec2::new(10.0, 10.0)).is_done());
        assert!(
            session
                .modal_update_keys(Vec2::new(110.0, 60.0), HandleKeys::default())
                .is_done()
        );
        assert!(session.modal_translate_moved());
        assert!(session.modal_confirm_on_wire(wire).is_done());

        assert_eq!(session.history().len(), steps + 1);
        assert!(session.document().connection(wire).is_none());
        assert!(has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            mix,
            SocketKey::IMAGE_A
        ));
        assert!(has_wire(
            &session,
            mix,
            SocketKey::IMAGE,
            output,
            SocketKey::IMAGE
        ));
        assert_eq!(session.document().connection_count(), 2);
        let moved_translation = session
            .document()
            .object(mix)
            .unwrap()
            .transform()
            .translation;
        assert_ne!(moved_translation, initial_translation);

        assert!(session.undo());
        assert_eq!(
            session
                .document()
                .object(mix)
                .unwrap()
                .transform()
                .translation,
            initial_translation
        );
        assert_eq!(
            session
                .document()
                .connection(wire)
                .map(|c| (c.from_object, c.to_object)),
            Some((image, output))
        );
        assert_eq!(session.document().connection_count(), 1);

        assert!(session.redo());
        assert_eq!(
            session
                .document()
                .object(mix)
                .unwrap()
                .transform()
                .translation,
            moved_translation
        );
        assert!(session.document().connection(wire).is_none());
        assert!(has_wire(
            &session,
            image,
            SocketKey::IMAGE,
            mix,
            SocketKey::IMAGE_A
        ));
        assert!(has_wire(
            &session,
            mix,
            SocketKey::IMAGE,
            output,
            SocketKey::IMAGE
        ));
    }

    #[test]
    fn alt_dragging_node_onto_wire_duplicates_and_splices_in_one_undo_step() {
        use crate::math::Vec2;
        use crate::ops::HandleKeys;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let img1 = add_image(&mut session, "a", b"asset-a");
        let invert = add_node(&mut session, NodeKind::Invert);
        let out1 = add_node(&mut session, NodeKind::ImageOutput);
        let _w1 = connect(&mut session, img1, invert);
        let _w2 = connect(&mut session, invert, out1);

        let img2 = add_image(&mut session, "b", b"asset-b");
        let out2 = add_node(&mut session, NodeKind::ImageOutput);
        let wire2 = connect(&mut session, img2, out2);

        session.select_only(invert);
        let steps = session.history().len();
        let objects_before = session.document().object_count();
        assert!(session.invoke_translate(Vec2::new(10.0, 10.0)).is_done());
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(120.0, 80.0),
                    HandleKeys {
                        shift: false,
                        control: false,
                        alt: true,
                    },
                )
                .is_done()
        );
        let clone_id = session.selection().active().expect("cloned selection");
        assert_ne!(clone_id, invert);
        assert!(session.modal_confirm_on_wire(wire2).is_done());

        assert_eq!(session.history().len(), steps + 1);
        assert_eq!(session.document().object_count(), objects_before + 1);
        assert!(session.document().connection(wire2).is_none());
        assert!(has_wire(
            &session,
            img1,
            SocketKey::IMAGE,
            invert,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            invert,
            SocketKey::IMAGE,
            out1,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            img2,
            SocketKey::IMAGE,
            clone_id,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            clone_id,
            SocketKey::IMAGE,
            out2,
            SocketKey::IMAGE
        ));
        assert_eq!(session.document().connection_count(), 4);

        assert!(session.undo());
        assert_eq!(session.document().object_count(), objects_before);
        assert!(session.document().object(clone_id).is_none());
        assert!(session.document().connection(wire2).is_some());
        assert!(has_wire(
            &session,
            img1,
            SocketKey::IMAGE,
            invert,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            invert,
            SocketKey::IMAGE,
            out1,
            SocketKey::IMAGE
        ));
        assert_eq!(session.document().connection_count(), 3);
    }

    #[test]
    fn dragging_incompatible_node_onto_wire_keeps_wire_intact() {
        use crate::math::Vec2;
        use crate::ops::HandleKeys;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let output = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, image, output);
        let math = add_node(&mut session, NodeKind::Value);

        session.select_only(math);
        assert!(session.invoke_translate(Vec2::new(0.0, 0.0)).is_done());
        assert!(
            session
                .modal_update_keys(Vec2::new(50.0, 20.0), HandleKeys::default())
                .is_done()
        );
        assert!(session.modal_confirm_on_wire(wire).is_done());

        assert!(session.document().connection(wire).is_some());
        assert_eq!(session.document().connection_count(), 1);
        assert_eq!(
            session
                .document()
                .object(math)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(50.0, 20.0)
        );
    }

    #[test]
    fn dragging_already_wired_node_over_other_wire_does_not_splice() {
        use crate::math::Vec2;
        use crate::ops::HandleKeys;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let img1 = add_image(&mut session, "a", b"asset-a");
        let out1 = add_node(&mut session, NodeKind::ImageOutput);
        let img2 = add_image(&mut session, "b", b"asset-b");
        let out2 = add_node(&mut session, NodeKind::ImageOutput);
        let wire2 = connect(&mut session, img2, out2);

        // 1. Input-only wired
        let blur_in = add_node(&mut session, NodeKind::Invert);
        let w_in = connect(&mut session, img1, blur_in);
        session.select_only(blur_in);
        assert!(session.invoke_translate(Vec2::ZERO).is_done());
        assert!(
            session
                .modal_update_keys(Vec2::new(20.0, 0.0), HandleKeys::default())
                .is_done()
        );
        assert!(session.modal_confirm_on_wire(wire2).is_done());
        assert!(session.document().connection(wire2).is_some());

        // 2. Output-only wired
        let blur_out = add_node(&mut session, NodeKind::Invert);
        let w_out = connect(&mut session, blur_out, out1);
        session.select_only(blur_out);
        assert!(session.invoke_translate(Vec2::ZERO).is_done());
        assert!(
            session
                .modal_update_keys(Vec2::new(20.0, 0.0), HandleKeys::default())
                .is_done()
        );
        assert!(session.modal_confirm_on_wire(wire2).is_done());
        assert!(session.document().connection(wire2).is_some());

        // 3. Fully wired
        let _ = session.exec(DisconnectSockets { connection: w_in });
        let _ = session.exec(DisconnectSockets { connection: w_out });
        let blur_both = add_node(&mut session, NodeKind::Invert);
        let _ = connect(&mut session, img1, blur_both);
        let _ = connect(&mut session, blur_both, out1);
        session.select_only(blur_both);
        assert!(session.invoke_translate(Vec2::ZERO).is_done());
        assert!(
            session
                .modal_update_keys(Vec2::new(20.0, 0.0), HandleKeys::default())
                .is_done()
        );
        assert!(session.modal_confirm_on_wire(wire2).is_done());
        assert!(session.document().connection(wire2).is_some());
    }

    #[test]
    fn dragging_mix_with_side_socket_wired_still_splices_free_image_path() {
        use crate::math::Vec2;
        use crate::ops::HandleKeys;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let img1 = add_image(&mut session, "a", b"asset-a");
        let out1 = add_node(&mut session, NodeKind::ImageOutput);
        let wire1 = connect(&mut session, img1, out1);

        let img2 = add_image(&mut session, "b", b"asset-b");
        let mix = add_node(&mut session, NodeKind::Mix);
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: img2,
                    from_socket: SocketKey::IMAGE,
                    to_object: mix,
                    to_socket: SocketKey::IMAGE_B,
                })
                .is_done()
        );

        session.select_only(mix);
        assert!(session.invoke_translate(Vec2::ZERO).is_done());
        assert!(
            session
                .modal_update_keys(Vec2::new(30.0, 10.0), HandleKeys::default())
                .is_done()
        );
        assert!(session.modal_confirm_on_wire(wire1).is_done());

        assert!(session.document().connection(wire1).is_none());
        assert!(has_wire(
            &session,
            img1,
            SocketKey::IMAGE,
            mix,
            SocketKey::IMAGE_A
        ));
        assert!(has_wire(
            &session,
            img2,
            SocketKey::IMAGE,
            mix,
            SocketKey::IMAGE_B
        ));
        assert!(has_wire(
            &session,
            mix,
            SocketKey::IMAGE,
            out1,
            SocketKey::IMAGE
        ));
        assert_eq!(session.document().connection_count(), 3);
    }

    #[test]
    fn dragging_layers_with_layer_2_wired_splices_into_layer_1() {
        use crate::data::{BlendLayer, NodeParams};
        use crate::math::Vec2;
        use crate::ops::HandleKeys;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let img1 = add_image(&mut session, "a", b"asset-a");
        let out1 = add_node(&mut session, NodeKind::ImageOutput);
        let wire1 = connect(&mut session, img1, out1);

        let img2 = add_image(&mut session, "b", b"asset-b");
        let layers = add_node(&mut session, NodeKind::BlendingEffect);
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: img2,
                    from_socket: SocketKey::IMAGE,
                    to_object: layers,
                    to_socket: SocketKey::IMAGE_B,
                })
                .is_done()
        );

        session.select_only(layers);
        assert!(session.invoke_translate(Vec2::ZERO).is_done());
        assert!(
            session
                .modal_update_keys(Vec2::new(30.0, 10.0), HandleKeys::default())
                .is_done()
        );
        assert!(session.modal_confirm_on_wire(wire1).is_done());

        assert!(session.document().connection(wire1).is_none());
        assert!(has_wire(
            &session,
            img1,
            SocketKey::IMAGE,
            layers,
            SocketKey::IMAGE_A
        ));
        assert!(has_wire(
            &session,
            img2,
            SocketKey::IMAGE,
            layers,
            SocketKey::IMAGE_B
        ));
        assert!(has_wire(
            &session,
            layers,
            SocketKey::IMAGE,
            out1,
            SocketKey::IMAGE
        ));
        assert_eq!(session.document().connection_count(), 3);

        // Also check a 3-layer node splices into Layer 1 (IMAGE_A), not Layer 3 (LAYER_2).
        let img3 = add_image(&mut session, "c", b"asset-c");
        let out2 = add_node(&mut session, NodeKind::ImageOutput);
        let wire2 = connect(&mut session, img3, out2);
        let three_layers = add_node(&mut session, NodeKind::BlendingEffect);
        let mut node_payload = NodePayload::new(NodeKind::BlendingEffect);
        node_payload.params = NodeParams::BlendingEffect {
            layers: vec![
                BlendLayer::new("Layer 1"),
                BlendLayer::new("Layer 2"),
                BlendLayer::new("Layer 3"),
            ],
        };
        assert!(
            session
                .exec(crate::ops::SetNode {
                    id: three_layers,
                    node: node_payload,
                    coalesce: false,
                })
                .is_done()
        );
        session.select_only(three_layers);
        assert!(session.invoke_translate(Vec2::ZERO).is_done());
        assert!(
            session
                .modal_update_keys(Vec2::new(30.0, 10.0), HandleKeys::default())
                .is_done()
        );
        assert!(session.modal_confirm_on_wire(wire2).is_done());
        assert!(has_wire(
            &session,
            img3,
            SocketKey::IMAGE,
            three_layers,
            SocketKey::IMAGE_A
        ));
        assert!(!has_wire(
            &session,
            img3,
            SocketKey::IMAGE,
            three_layers,
            SocketKey::LAYER_2
        ));
    }

    #[test]
    fn clicking_without_moving_does_not_splice_on_wire() {
        use crate::math::Vec2;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let image = add_image(&mut session, "a", b"asset-a");
        let output = add_node(&mut session, NodeKind::ImageOutput);
        let wire = connect(&mut session, image, output);
        let invert = add_node(&mut session, NodeKind::Invert);

        session.select_only(invert);
        let steps = session.history().len();
        assert!(session.invoke_translate(Vec2::new(10.0, 10.0)).is_done());
        assert!(!session.modal_translate_moved());
        assert!(session.modal_confirm_on_wire(wire).is_done());

        assert_eq!(session.history().len(), steps);
        assert!(session.document().connection(wire).is_some());
        assert_eq!(session.document().connection_count(), 1);
    }

    #[test]
    fn dragging_node_onto_wire_rejects_cycles() {
        use crate::math::Vec2;
        use crate::ops::HandleKeys;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = add_node(&mut session, NodeKind::Invert);
        let b = add_node(&mut session, NodeKind::Invert);
        let c = add_node(&mut session, NodeKind::Mix);

        // Chain: a -> b, and c feeds b? Let's make: c -> a (via Image_B? no, c.Image -> a.Image)
        // Wait: if we want c spliced onto a -> b, and c already reaches a (c -> a), or b reaches c (b -> c).
        // Make b -> c (on c.Image_B) and try to splice c onto a -> b.
        // Then c.Image -> b would close b -> c -> b!
        let wire_ab = connect(&mut session, a, b);
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: b,
                    from_socket: SocketKey::IMAGE,
                    to_object: c,
                    to_socket: SocketKey::IMAGE_B,
                })
                .is_done()
        );
        let conn_ab = session.document().connection(wire_ab).unwrap();
        assert!(
            !session
                .document()
                .wire_splice_for_node(c, conn_ab)
                .connects()
        );

        session.select_only(c);
        assert!(session.invoke_translate(Vec2::ZERO).is_done());
        assert!(
            session
                .modal_update_keys(Vec2::new(25.0, 0.0), HandleKeys::default())
                .is_done()
        );
        assert!(session.modal_confirm_on_wire(wire_ab).is_done());

        assert!(session.document().connection(wire_ab).is_some());
        assert_eq!(session.document().connection_count(), 2);
    }

    #[test]
    fn vector_math_splices_onto_both_vec2_and_image_wires() {
        use crate::math::Vec2;
        use crate::{NodeParams, VectorXyMode};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let img = add_image(&mut session, "img", b"asset-img");
        let out = add_node(&mut session, NodeKind::ImageOutput);
        let img_wire = connect(&mut session, img, out);
        let vm_img = add_node(&mut session, NodeKind::VectorMath);
        let img_conn = session.document().connection(img_wire).unwrap();
        let img_splice = session.document().wire_splice_for_node(vm_img, img_conn);
        assert!(img_splice.connects());
        assert_eq!(img_splice.input, Some(SocketKey::VECTOR_A));
        assert_eq!(img_splice.output, Some(SocketKey::IMAGE));

        let OpResult::Done(xy_a) = session.exec(AddObject {
            name: "XY A".into(),
            object: NewObject::Node(NodePayload::from_params(
                NodeParams::VectorXy {
                    mode: VectorXyMode::Combine,
                    x: 1.0,
                    y: 2.0,
                },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add xy_a");
        };
        let OpResult::Done(xy_b) = session.exec(AddObject {
            name: "XY B".into(),
            object: NewObject::Node(NodePayload::from_params(
                NodeParams::VectorXy {
                    mode: VectorXyMode::Separate,
                    x: 0.0,
                    y: 0.0,
                },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add xy_b");
        };
        let OpResult::Done(vec_wire) = session.exec(ConnectSockets {
            from_object: xy_a,
            from_socket: SocketKey::VECTOR,
            to_object: xy_b,
            to_socket: SocketKey::VECTOR,
        }) else {
            panic!("connect vec2");
        };
        let vm_vec = add_node(&mut session, NodeKind::VectorMath);
        let vec_conn = session.document().connection(vec_wire).unwrap();
        let vec_splice = session.document().wire_splice_for_node(vm_vec, vec_conn);
        assert!(vec_splice.connects());
        assert_eq!(vec_splice.input, Some(SocketKey::VECTOR_A));
        assert_eq!(vec_splice.output, Some(SocketKey::VECTOR));
    }

    #[test]
    fn splice_reroutes_on_wires_bundles_by_output_socket_in_one_undo_step() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let img = add_image(&mut session, "hero", b"hero-bytes");
        let inv = add_node(&mut session, NodeKind::Invert);
        let untouched_out = add_node(&mut session, NodeKind::ImageOutput);
        let math_a = add_node(&mut session, NodeKind::Math);
        let math_b = add_node(&mut session, NodeKind::Math);

        let w_img = connect(&mut session, img, inv);
        let w_untouched = connect(&mut session, img, untouched_out);
        let OpResult::Done(w_w1) = session.exec(ConnectSockets {
            from_object: img,
            from_socket: SocketKey::WIDTH,
            to_object: math_a,
            to_socket: SocketKey::A,
        }) else {
            panic!("connect w1");
        };
        let OpResult::Done(w_w2) = session.exec(ConnectSockets {
            from_object: img,
            from_socket: SocketKey::WIDTH,
            to_object: math_b,
            to_socket: SocketKey::A,
        }) else {
            panic!("connect w2");
        };
        let OpResult::Done(w_h1) = session.exec(ConnectSockets {
            from_object: img,
            from_socket: SocketKey::HEIGHT,
            to_object: math_a,
            to_socket: SocketKey::B,
        }) else {
            panic!("connect h1");
        };
        let OpResult::Done(w_h2) = session.exec(ConnectSockets {
            from_object: img,
            from_socket: SocketKey::HEIGHT,
            to_object: math_b,
            to_socket: SocketKey::B,
        }) else {
            panic!("connect h2");
        };

        let steps = session.history().len();
        let OpResult::Done(created) = session.exec(SpliceReroutesOnWires {
            bundles: vec![
                RerouteBundleSpec {
                    connections: vec![w_img],
                    position: crate::math::Vec2::new(200.0, 100.0),
                    parent: None,
                },
                RerouteBundleSpec {
                    connections: vec![w_w1, w_w2],
                    position: crate::math::Vec2::new(200.0, 136.0),
                    parent: None,
                },
                RerouteBundleSpec {
                    connections: vec![w_h1, w_h2],
                    position: crate::math::Vec2::new(200.0, 172.0),
                    parent: None,
                },
            ],
        }) else {
            panic!("splice reroutes failed");
        };
        assert_eq!(created.len(), 3);
        assert_eq!(session.history().len(), steps + 1);
        // 3 incoming + 5 outgoing + 1 untouched = 9 wires
        assert_eq!(session.document().connection_count(), 9);
        assert!(session.document().connection(w_untouched).is_some());
        assert!(session.document().connection(w_img).is_none());
        assert_eq!(
            session
                .document()
                .connection_to_input(math_a, SocketKey::A)
                .map(|(_, c)| c.from_object),
            Some(created[1])
        );
        assert_eq!(
            session
                .document()
                .connection_to_input(math_b, SocketKey::A)
                .map(|(_, c)| c.from_object),
            Some(created[1])
        );
        assert_eq!(
            session
                .document()
                .connection_to_input(math_a, SocketKey::B)
                .map(|(_, c)| c.from_object),
            Some(created[2])
        );
        assert_eq!(
            session
                .document()
                .connection_to_input(math_b, SocketKey::B)
                .map(|(_, c)| c.from_object),
            Some(created[2])
        );

        assert!(session.undo());
        assert_eq!(session.document().connection_count(), 6);
        for id in &created {
            assert!(session.document().object(*id).is_none());
        }
        assert!(session.document().connection(w_img).is_some());
        assert!(session.document().connection(w_w1).is_some());
        assert!(session.document().connection(w_w2).is_some());
        assert!(session.document().connection(w_h1).is_some());
        assert!(session.document().connection(w_h2).is_some());

        assert!(session.redo());
        assert_eq!(session.document().connection_count(), 9);
        for id in &created {
            assert!(session.document().object(*id).is_some());
        }
    }
}
