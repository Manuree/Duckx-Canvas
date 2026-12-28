//! Group / ungroup and Clip Group (Make / Release Clipping Mask) in one undo step.

use std::collections::HashSet;

use crate::context::Context;
use crate::data::{
    Connection, Document, Group, NodeKind, NodeParams, NodePayload, Payload, SocketDir, SocketKey,
    can_clip_members, group_members, is_clip_group, is_frame, is_group, is_node_group,
    nearest_node_group_parent, union_tight_aabb,
};
use crate::math::{Transform2D, Vec2};
use crate::ops::delete::FlowDetach;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;
use crate::{ConnectionId, ObjectId};

fn execute_group(ids: Vec<ObjectId>, name: &str, session: &mut Session) -> OpResult<ObjectId> {
    let Some(ordered) = groupable_ids(&session.document, &ids) else {
        return OpResult::Rejected(OpReject::PollFailed);
    };
    let Some(bounds) = union_tight_aabb(&session.document, &ordered) else {
        return OpResult::Rejected(OpReject::PollFailed);
    };
    let width = (bounds.max.x - bounds.min.x).max(Group::MIN_EXTENT);
    let height = (bounds.max.y - bounds.min.y).max(Group::MIN_EXTENT);
    let parent = common_parent(&session.document, &ordered);
    let transform = Transform2D {
        translation: Vec2::new(bounds.min.x, bounds.min.y),
        ..Transform2D::IDENTITY
    };
    let group_name = if name.trim().is_empty() {
        "Group"
    } else {
        name.trim()
    };

    let Ok(group_id) =
        session
            .document
            .add_group(group_name, Group::new(width, height), transform, parent)
    else {
        return OpResult::Rejected(OpReject::PollFailed);
    };
    let Some(group_state) = session.document.snapshot(group_id) else {
        let _ = session.remove_object(group_id);
        return OpResult::Rejected(OpReject::PollFailed);
    };

    let mut deltas = vec![ObjectDelta::Add {
        id: group_id,
        state: group_state,
    }];
    for &id in &ordered {
        let Some(before) = session.document.object(id).map(|o| o.parent()) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if before == Some(group_id) {
            continue;
        }
        if session.document.set_parent(id, Some(group_id)).is_err() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        deltas.push(ObjectDelta::Parent {
            id,
            before,
            after: Some(group_id),
        });
    }

    session.select_only(group_id);
    session.commit_held(CommittedEdit::Group, deltas);
    OpResult::Done(group_id)
}

/// Creates a [`Payload::Group`] named `"Group"` and reparents the selected objects into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupObjects {
    pub ids: Vec<ObjectId>,
}

impl OneShot for GroupObjects {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        groupable_ids(document, &self.ids).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        execute_group(self.ids, "Group", session)
    }
}

/// Creates a [`Payload::Group`] with a custom name and reparents the selected objects into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupObjectsNamed {
    pub ids: Vec<ObjectId>,
    pub name: String,
}

impl OneShot for GroupObjectsNamed {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        groupable_ids(document, &self.ids).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        execute_group(self.ids, &self.name, session)
    }
}

/// Wraps selected nodes in a [`NodeKind::NodeGroup`].
///
/// Non-node objects in `ids` are left where they are. Wires that cross the new
/// boundary become ports on the group card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupNodes {
    pub ids: Vec<ObjectId>,
}

impl OneShot for GroupNodes {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        node_group_member_ids(document, &self.ids).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        let Some(ordered) = node_group_member_ids(&session.document, &self.ids) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(bounds) = union_tight_aabb(&session.document, &ordered) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let node = NodePayload::new(NodeKind::NodeGroup);
        let transform = Transform2D {
            translation: Vec2::new(
                (bounds.min.x + bounds.max.x) * 0.5 - node.width * 0.5,
                (bounds.min.y + bounds.max.y) * 0.5 - node.height * 0.5,
            ),
            ..Transform2D::IDENTITY
        };
        let parent = common_parent(&session.document, &ordered);
        let Ok(group_id) = session
            .document
            .add_node("Node Group", node, transform, parent)
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(group_state) = session.document.snapshot(group_id) else {
            let _ = session.remove_object(group_id);
            return OpResult::Rejected(OpReject::PollFailed);
        };

        let mut deltas = vec![ObjectDelta::Add {
            id: group_id,
            state: group_state,
        }];
        for &id in &ordered {
            let Some(before) = session.document.object(id).map(|object| object.parent()) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            if before == Some(group_id) {
                continue;
            }
            if session.document.set_parent(id, Some(group_id)).is_err() {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            deltas.push(ObjectDelta::Parent {
                id,
                before,
                after: Some(group_id),
            });
        }

        let payload_before = session.document.object_payload(group_id);
        let wire_deltas = rewrite_boundary_wires(&mut session.document, group_id, &ordered);
        if let Some(before) = payload_before
            && let Some(after) = session.document.object_payload(group_id)
            && before != after
        {
            deltas.push(ObjectDelta::Payload {
                id: group_id,
                before,
                after,
            });
        }
        deltas.extend(wire_deltas);
        deltas.extend(install_group_interface(&mut session.document, group_id));

        session.select_only(group_id);
        session.commit_held(CommittedEdit::Group, deltas);
        OpResult::Done(group_id)
    }
}

/// Removes a group and reparents its children to the group's former parent.
///
/// A node group is released the same way: members stay, and wires on the card
/// move back onto those members.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UngroupObjects {
    pub id: ObjectId,
}

impl OneShot for UngroupObjects {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        can_ungroup(document, self.id)
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        if !can_ungroup(&session.document, self.id) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let Some(group_obj) = session.document.object(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let parent = group_obj.parent();
        let children: Vec<ObjectId> = session.document.children(self.id);
        if children.is_empty() {
            // Empty group: just delete it.
            let Some(state) = session.document.snapshot(self.id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            let mut deltas = vec![ObjectDelta::Remove { id: self.id, state }];
            for (conn_id, connection) in session
                .document
                .connections_touching(&HashSet::from([self.id]))
            {
                deltas.push(ObjectDelta::Disconnect {
                    id: conn_id,
                    connection,
                });
            }
            let flows = FlowDetach::capture(&session.document, &HashSet::from([self.id]));
            session.remove_object(self.id);
            flows.finish(&session.document, &mut deltas);
            session.clear_selection();
            session.commit_held(CommittedEdit::Ungroup, deltas);
            return OpResult::Done(Vec::new());
        }

        let mut deltas = Vec::new();
        let mut released = Vec::new();
        let mut interface_children = Vec::new();
        for &child in &children {
            if is_node_group(&session.document, self.id)
                && is_group_interface(&session.document, child)
            {
                interface_children.push(child);
                continue;
            }
            let Some(before) = session.document.object(child).map(|o| o.parent()) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            if session.document.set_parent(child, parent).is_err() {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            deltas.push(ObjectDelta::Parent {
                id: child,
                before,
                after: parent,
            });
            released.push(child);
        }
        if is_node_group(&session.document, self.id) {
            deltas.extend(release_node_group_wires(&mut session.document, self.id));
        }
        for child in interface_children {
            let Some(state) = session.document.snapshot(child) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            for (conn_id, connection) in session
                .document
                .connections_touching(&HashSet::from([child]))
            {
                if session.document.disconnect(conn_id) {
                    deltas.push(ObjectDelta::Disconnect {
                        id: conn_id,
                        connection,
                    });
                }
            }
            deltas.push(ObjectDelta::Remove { id: child, state });
            session.remove_object(child);
        }

        let Some(state) = session.document.snapshot(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        for (conn_id, connection) in session
            .document
            .connections_touching(&HashSet::from([self.id]))
        {
            deltas.push(ObjectDelta::Disconnect {
                id: conn_id,
                connection,
            });
        }
        deltas.push(ObjectDelta::Remove { id: self.id, state });
        let flows = FlowDetach::capture(&session.document, &HashSet::from([self.id]));
        session.remove_object(self.id);
        flows.finish(&session.document, &mut deltas);
        session.select_set(released.iter().copied());
        session.commit_held(CommittedEdit::Ungroup, deltas);
        OpResult::Done(released)
    }
}

fn is_group_interface(document: &Document, id: ObjectId) -> bool {
    matches!(
        document.object_payload(id),
        Some(Payload::Node(node))
            if matches!(node.params, NodeParams::GroupInput | NodeParams::GroupOutput)
    )
}

/// Creates Group Input and Group Output when missing, and wires them to the group's ports.
pub(crate) fn install_group_interface(
    document: &mut Document,
    group: ObjectId,
) -> Vec<ObjectDelta> {
    install_group_interface_for_edit(document, group, None)
}

/// Like [`install_group_interface`], but when `only_wire_new` is `Some(keys)`, only auto-wires
/// bound ports whose key is in `keys` so manual internal disconnects stay intact.
pub(crate) fn install_group_interface_for_edit(
    document: &mut Document,
    group: ObjectId,
    only_wire_new: Option<&HashSet<SocketKey>>,
) -> Vec<ObjectDelta> {
    if !is_node_group(document, group) {
        return Vec::new();
    }
    let mut deltas = Vec::new();
    let input = ensure_interface_node(document, group, NodeKind::GroupInput, &mut deltas);
    let output = ensure_interface_node(document, group, NodeKind::GroupOutput, &mut deltas);
    let Some(data) = document.node_group_data(group) else {
        return deltas;
    };
    let in_keys: HashSet<SocketKey> = data
        .ports
        .iter()
        .filter(|port| port.dir == SocketDir::In)
        .map(|port| port.key)
        .collect();
    let out_keys: HashSet<SocketKey> = data
        .ports
        .iter()
        .filter(|port| port.dir == SocketDir::Out)
        .map(|port| port.key)
        .collect();
    if let Some(input) = input {
        prune_interface_wires(document, input, &in_keys, SocketDir::Out, &mut deltas);
    }
    if let Some(output) = output {
        prune_interface_wires(document, output, &out_keys, SocketDir::In, &mut deltas);
    }
    for port in data.ports {
        if only_wire_new.is_some_and(|keys| !keys.contains(&port.key)) {
            continue;
        }
        if port.member_key.is_empty() {
            continue;
        }
        let Some(member) = document.object_by_key(&port.member_key) else {
            continue;
        };
        if is_group_interface(document, member) {
            continue;
        }
        if port.dir == SocketDir::In {
            let Some(input) = input else { continue };
            if document.connection_to_input(member, port.socket).is_some() {
                continue;
            }
            record_connect(document, input, port.key, member, port.socket, &mut deltas);
        } else {
            let Some(output) = output else { continue };
            if document.connection_to_input(output, port.key).is_some() {
                continue;
            }
            record_connect(document, member, port.socket, output, port.key, &mut deltas);
        }
    }
    deltas
}

fn ensure_interface_node(
    document: &mut Document,
    group: ObjectId,
    kind: NodeKind,
    deltas: &mut Vec<ObjectDelta>,
) -> Option<ObjectId> {
    if let Some(existing) = document.children(group).into_iter().find(|id| {
        matches!(
            document.object_payload(*id),
            Some(Payload::Node(node)) if node.kind() == kind
        )
    }) {
        return Some(existing);
    }
    let spot = interface_translation(document, group, kind);
    let node = NodePayload::new(kind);
    let name = kind.default_title();
    let id = document
        .add_node(
            name,
            node,
            Transform2D {
                translation: spot,
                ..Transform2D::IDENTITY
            },
            Some(group),
        )
        .ok()?;
    let state = document.snapshot(id)?;
    deltas.push(ObjectDelta::Add { id, state });
    Some(id)
}

fn interface_translation(document: &Document, group: ObjectId, kind: NodeKind) -> Vec2 {
    let content: Vec<ObjectId> = document
        .children(group)
        .into_iter()
        .filter(|id| !is_group_interface(document, *id))
        .collect();
    if let Some(bounds) = union_tight_aabb(document, &content) {
        let y = bounds.min.y;
        return if kind == NodeKind::GroupInput {
            Vec2::new(bounds.min.x - 248.0, y)
        } else {
            Vec2::new(bounds.max.x + 48.0, y)
        };
    }
    let origin = document
        .object(group)
        .map(|object| object.transform().translation)
        .unwrap_or(Vec2::ZERO);
    if kind == NodeKind::GroupInput {
        Vec2::new(origin.x - 280.0, origin.y)
    } else {
        Vec2::new(origin.x + 280.0, origin.y)
    }
}

fn prune_interface_wires(
    document: &mut Document,
    node: ObjectId,
    live: &HashSet<SocketKey>,
    dir: SocketDir,
    deltas: &mut Vec<ObjectDelta>,
) {
    let touching = document.connections_touching(&HashSet::from([node]));
    for (id, connection) in touching {
        let stale = match dir {
            SocketDir::Out => {
                connection.from_object == node
                    && (!live.contains(&connection.from_socket)
                        || !interface_wire_compatible(document, connection))
            }
            SocketDir::In => {
                connection.to_object == node
                    && (!live.contains(&connection.to_socket)
                        || !interface_wire_compatible(document, connection))
            }
        };
        if stale && document.disconnect(id) {
            deltas.push(ObjectDelta::Disconnect { id, connection });
        }
    }
}

fn interface_wire_compatible(document: &Document, conn: Connection) -> bool {
    let Some(from_def) = document.get_socket(conn.from_object, conn.from_socket, SocketDir::Out)
    else {
        return false;
    };
    let Some(to_def) = document.get_socket(conn.to_object, conn.to_socket, SocketDir::In) else {
        return false;
    };
    crate::data::input_accepts(from_def.ty, &to_def)
}

fn record_connect(
    document: &mut Document,
    from: ObjectId,
    from_socket: SocketKey,
    to: ObjectId,
    to_socket: SocketKey,
    deltas: &mut Vec<ObjectDelta>,
) {
    let Ok(id) = document.connect(from, from_socket, to, to_socket) else {
        return;
    };
    let Some(connection) = document.connection(id) else {
        return;
    };
    deltas.push(ObjectDelta::Connect { id, connection });
}

fn interface_missing(document: &Document, group: ObjectId) -> bool {
    if !is_node_group(document, group) {
        return false;
    }
    let children = document.children(group);
    let has_input = children.iter().any(|id| {
        matches!(
            document.object_payload(*id),
            Some(Payload::Node(node)) if matches!(node.params, NodeParams::GroupInput)
        )
    });
    let has_output = children.iter().any(|id| {
        matches!(
            document.object_payload(*id),
            Some(Payload::Node(node)) if matches!(node.params, NodeParams::GroupOutput)
        )
    });
    if !has_input || !has_output {
        return true;
    }
    let Some(data) = document.node_group_data(group) else {
        return false;
    };
    let input = children.iter().copied().find(|id| {
        matches!(
            document.object_payload(*id),
            Some(Payload::Node(node)) if matches!(node.params, NodeParams::GroupInput)
        )
    });
    let output = children.iter().copied().find(|id| {
        matches!(
            document.object_payload(*id),
            Some(Payload::Node(node)) if matches!(node.params, NodeParams::GroupOutput)
        )
    });
    data.ports.iter().any(|port| {
        let Some(member) = document.object_by_key(&port.member_key) else {
            return false;
        };
        if port.dir == SocketDir::In {
            input.is_some_and(|input| {
                document.connection_to_input(member, port.socket).is_none()
                    && document
                        .connections_from(input)
                        .iter()
                        .all(|(_, conn)| conn.from_socket != port.key)
            })
        } else {
            output.is_some_and(|output| document.connection_to_input(output, port.key).is_none())
        }
    })
}

/// Adds the Group Input and Group Output nodes Blender shows inside a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnsureGroupInterface {
    pub id: ObjectId,
}

impl OneShot for EnsureGroupInterface {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        interface_missing(document, self.id)
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        if !interface_missing(&session.document, self.id) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let deltas = install_group_interface(&mut session.document, self.id);
        if deltas.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit_held(CommittedEdit::Group, deltas);
        OpResult::Done(())
    }
}

fn can_ungroup(document: &Document, id: ObjectId) -> bool {
    is_group(document, id) || is_node_group(document, id)
}

fn node_group_member_ids(document: &Document, ids: &[ObjectId]) -> Option<Vec<ObjectId>> {
    let mut wanted = HashSet::new();
    for &id in ids {
        if !matches!(document.object_payload(id), Some(Payload::Node(_))) {
            continue;
        }
        if is_group_interface(document, id) {
            continue;
        }
        if let Some(outer) = nearest_node_group_parent(document, id)
            && ids.contains(&outer)
        {
            continue;
        }
        wanted.insert(id);
    }
    if wanted.len() < 2 {
        return None;
    }
    let ordered: Vec<ObjectId> = document
        .stack_order()
        .into_iter()
        .filter(|id| wanted.contains(id))
        .collect();
    (ordered.len() == wanted.len()).then_some(ordered)
}

fn write_group_params(
    document: &mut Document,
    group: ObjectId,
    params: crate::data::NodeParams,
) -> bool {
    let Some(Payload::Node(mut node)) = document.object_payload(group) else {
        return false;
    };
    node.params = params;
    node.sync_height();
    document.replace_payload(group, Payload::Node(node))
}

/// Connects a wire and records a payload change on any group other than `skip`.
fn connect_rewritten(
    document: &mut Document,
    from: ObjectId,
    from_socket: SocketKey,
    to: ObjectId,
    to_socket: SocketKey,
    skip: ObjectId,
    deltas: &mut Vec<ObjectDelta>,
) -> Result<ConnectionId, ()> {
    let own_before = document.object_payload(skip);
    let foreign = document
        .crossing_out_of_group(from, to)
        .filter(|group| *group != skip);
    let foreign_before = foreign.and_then(|group| {
        document
            .object_payload(group)
            .map(|payload| (group, payload))
    });
    match document.connect(from, from_socket, to, to_socket) {
        Ok(id) => {
            if let Some((group, before)) = foreign_before
                && let Some(after) = document.object_payload(group)
                && before != after
            {
                deltas.push(ObjectDelta::Payload {
                    id: group,
                    before,
                    after,
                });
            }
            Ok(id)
        }
        Err(_) => {
            if let Some((group, before)) = foreign_before {
                let _ = document.replace_payload(group, before);
            }
            if let Some(before) = own_before {
                let _ = document.replace_payload(skip, before);
            }
            Err(())
        }
    }
}

fn push_rewritten(
    document: &Document,
    old_id: ConnectionId,
    old: Connection,
    new_id: ConnectionId,
    extra: Vec<ObjectDelta>,
    deltas: &mut Vec<ObjectDelta>,
) {
    deltas.push(ObjectDelta::Disconnect {
        id: old_id,
        connection: old,
    });
    deltas.extend(extra);
    if let Some(connection) = document.connection(new_id) {
        deltas.push(ObjectDelta::Connect {
            id: new_id,
            connection,
        });
    }
}

fn rewrite_boundary_wires(
    document: &mut Document,
    group: ObjectId,
    members: &[ObjectId],
) -> Vec<ObjectDelta> {
    let member_set: HashSet<ObjectId> = members.iter().copied().collect();
    let touching = document.connections_touching(&member_set);
    let mut deltas = Vec::new();
    for (conn_id, conn) in touching {
        let from_in = nearest_node_group_parent(document, conn.from_object) == Some(group);
        let to_in = nearest_node_group_parent(document, conn.to_object) == Some(group);
        if from_in == to_in {
            continue;
        }
        if from_in {
            republish_output(document, group, conn_id, conn, &mut deltas);
        } else {
            republish_input(document, group, conn_id, conn, &mut deltas);
        }
    }
    deltas
}

fn republish_output(
    document: &mut Document,
    group: ObjectId,
    conn_id: ConnectionId,
    conn: Connection,
    deltas: &mut Vec<ObjectDelta>,
) {
    if !document.disconnect(conn_id) {
        return;
    }
    let mut extra = Vec::new();
    match connect_rewritten(
        document,
        conn.from_object,
        conn.from_socket,
        conn.to_object,
        conn.to_socket,
        group,
        &mut extra,
    ) {
        Ok(new_id) => push_rewritten(document, conn_id, conn, new_id, extra, deltas),
        Err(()) => {
            document.restore_connection(conn_id, conn);
        }
    }
}

fn republish_input(
    document: &mut Document,
    group: ObjectId,
    conn_id: ConnectionId,
    conn: Connection,
    deltas: &mut Vec<ObjectDelta>,
) {
    if document
        .get_socket(conn.to_object, conn.to_socket, SocketDir::In)
        .is_none()
    {
        return;
    }
    if !document.disconnect(conn_id) {
        return;
    }
    let Some(params) = document.toggled_group_params(group, conn.to_object, conn.to_socket) else {
        document.restore_connection(conn_id, conn);
        return;
    };
    if !write_group_params(document, group, params) {
        document.restore_connection(conn_id, conn);
        return;
    }
    let port = document
        .object(conn.to_object)
        .map(|object| object.key().to_string())
        .and_then(|member_key| {
            document
                .node_group_data(group)?
                .binding(&member_key, conn.to_socket, SocketDir::In)
                .map(|port| port.key)
        });
    let Some(port) = port else {
        unpin_member(document, group, conn.to_object, conn.to_socket);
        document.restore_connection(conn_id, conn);
        return;
    };
    let mut extra = Vec::new();
    match connect_rewritten(
        document,
        conn.from_object,
        conn.from_socket,
        group,
        port,
        group,
        &mut extra,
    ) {
        Ok(new_id) => push_rewritten(document, conn_id, conn, new_id, extra, deltas),
        Err(()) => {
            unpin_member(document, group, conn.to_object, conn.to_socket);
            document.restore_connection(conn_id, conn);
        }
    }
}

fn unpin_member(document: &mut Document, group: ObjectId, member: ObjectId, socket: SocketKey) {
    if let Some(params) = document.toggled_group_params(group, member, socket) {
        let _ = write_group_params(document, group, params);
    }
}

fn release_node_group_wires(document: &mut Document, group: ObjectId) -> Vec<ObjectDelta> {
    let Some(data) = document.node_group_data(group) else {
        return Vec::new();
    };
    let ports = data.ports.clone();
    let (inputs, outputs) = document.group_interface_nodes(group);
    let mut input_targets: std::collections::HashMap<SocketKey, Vec<(ObjectId, SocketKey)>> =
        std::collections::HashMap::new();
    for gi in &inputs {
        for (_, gi_conn) in document.connections_from(*gi) {
            if !is_group_interface(document, gi_conn.to_object) {
                input_targets
                    .entry(gi_conn.from_socket)
                    .or_default()
                    .push((gi_conn.to_object, gi_conn.to_socket));
            }
        }
    }
    let mut output_sources: std::collections::HashMap<SocketKey, (ObjectId, SocketKey)> =
        std::collections::HashMap::new();
    for go in &outputs {
        for (_, go_conn) in document.connections_to(*go) {
            if is_group_interface(document, go_conn.from_object) {
                // Pass-through GroupInput -> GroupOutput: resolve external source feeding GroupInput.
                if let Some((_, ext_conn)) =
                    document.connection_to_input(group, go_conn.from_socket)
                {
                    output_sources.insert(
                        go_conn.to_socket,
                        (ext_conn.from_object, ext_conn.from_socket),
                    );
                }
            } else {
                output_sources.insert(
                    go_conn.to_socket,
                    (go_conn.from_object, go_conn.from_socket),
                );
            }
        }
    }

    let touching = document.connections_touching(&HashSet::from([group]));
    let mut deltas = Vec::new();
    let iface_set: HashSet<ObjectId> = inputs.iter().chain(outputs.iter()).copied().collect();
    if !iface_set.is_empty() {
        for (conn_id, conn) in document.connections_touching(&iface_set) {
            if document.disconnect(conn_id) {
                deltas.push(ObjectDelta::Disconnect {
                    id: conn_id,
                    connection: conn,
                });
            }
        }
    }
    for (conn_id, conn) in touching {
        if conn.from_object == group {
            let source = output_sources.get(&conn.from_socket).copied().or_else(|| {
                let port = ports
                    .iter()
                    .find(|port| port.key == conn.from_socket && port.dir == SocketDir::Out)?;
                if port.member_key.is_empty() {
                    return None;
                }
                Some((document.object_by_key(&port.member_key)?, port.socket))
            });
            let Some((src_obj, src_sock)) = source else {
                continue;
            };
            if !document.disconnect(conn_id) {
                continue;
            }
            let mut extra = Vec::new();
            match connect_rewritten(
                document,
                src_obj,
                src_sock,
                conn.to_object,
                conn.to_socket,
                group,
                &mut extra,
            ) {
                Ok(new_id) => push_rewritten(document, conn_id, conn, new_id, extra, &mut deltas),
                Err(()) => {
                    document.restore_connection(conn_id, conn);
                }
            }
        } else if conn.to_object == group {
            let mut targets = input_targets
                .get(&conn.to_socket)
                .cloned()
                .unwrap_or_default();
            if targets.is_empty()
                && let Some(port) = ports
                    .iter()
                    .find(|port| port.key == conn.to_socket && port.dir == SocketDir::In)
                && !port.member_key.is_empty()
                && let Some(member) = document.object_by_key(&port.member_key)
            {
                targets.push((member, port.socket));
            }
            if targets.is_empty() {
                continue;
            }
            if !document.disconnect(conn_id) {
                continue;
            }
            deltas.push(ObjectDelta::Disconnect {
                id: conn_id,
                connection: conn,
            });
            for (dst_obj, dst_sock) in targets {
                let mut extra = Vec::new();
                if let Ok(new_id) = connect_rewritten(
                    document,
                    conn.from_object,
                    conn.from_socket,
                    dst_obj,
                    dst_sock,
                    group,
                    &mut extra,
                ) {
                    deltas.extend(extra);
                    if let Some(connection) = document.connection(new_id) {
                        deltas.push(ObjectDelta::Connect {
                            id: new_id,
                            connection,
                        });
                    }
                }
            }
        }
    }
    deltas
}

fn groupable_ids(document: &Document, ids: &[ObjectId]) -> Option<Vec<ObjectId>> {
    let mut wanted = HashSet::new();
    for &id in ids {
        if document.object(id).is_none() || is_frame(document, id) {
            return None;
        }
        if matches!(document.object_payload_ref(id), Some(Payload::Flow(_))) {
            continue;
        }
        // Skip ids that are already nested under another selected group.
        if let Some(outer) = crate::data::outermost_group(document, id)
            && ids.contains(&outer)
            && outer != id
        {
            continue;
        }
        wanted.insert(id);
    }
    if wanted.len() < 2 {
        return None;
    }
    let ordered: Vec<ObjectId> = document
        .stack_order()
        .into_iter()
        .filter(|id| wanted.contains(id))
        .collect();
    (ordered.len() == wanted.len()).then_some(ordered)
}

fn common_parent(document: &Document, ids: &[ObjectId]) -> Option<ObjectId> {
    let mut iter = ids.iter().filter_map(|id| document.object(*id)?.parent());
    let first = iter.next()?;
    iter.all(|p| p == first).then_some(first)
}

fn set_group_clip(
    session: &mut Session,
    group_id: ObjectId,
    clip: bool,
    rename: Option<&str>,
) -> OpResult<ObjectId> {
    let Some(Payload::Group(mut group)) = session.document.object_payload(group_id) else {
        return OpResult::Rejected(OpReject::PollFailed);
    };
    let mut deltas = Vec::new();
    if group.clip != clip {
        let before = Payload::Group(group.clone());
        group.clip = clip;
        let after = Payload::Group(group);
        session.document.retain_payload(&before);
        if !session.document.replace_payload(group_id, after.clone()) {
            session.document.release_payload(&before);
            session.document.release_payload(&after);
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.document.retain_payload(&after);
        session.document.release_payload(&after);
        deltas.push(ObjectDelta::Payload {
            id: group_id,
            before,
            after,
        });
    }
    if let Some(new_name) = rename.map(str::trim).filter(|s| !s.is_empty())
        && let Some(before_name) = session.document.object(group_id).map(|o| o.name().to_string())
        && before_name != new_name
    {
        session.document.set_name(group_id, new_name.to_string());
        deltas.push(ObjectDelta::Name {
            id: group_id,
            before: before_name,
            after: new_name.to_string(),
        });
    }
    if deltas.is_empty() {
        return OpResult::Done(group_id);
    }
    session.select_only(group_id);
    session.commit_held(CommittedEdit::Group, deltas);
    OpResult::Done(group_id)
}

/// Turns the selection into a Clip Group: front-most Path child masks the rest.
///
/// Accepts either one existing group (with a Path + content) or 2+ objects that
/// will be grouped first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MakeClippingMask {
    pub ids: Vec<ObjectId>,
}

/// Turns the selection into a Clip Group with a custom group name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MakeClippingMaskNamed {
    pub ids: Vec<ObjectId>,
    pub name: String,
}

fn can_execute_make_clipping_mask(document: &Document, ids: &[ObjectId]) -> bool {
    if ids.len() == 1 && is_group(document, ids[0]) {
        let members = group_members(document, ids[0]);
        return !is_clip_group(document, ids[0]) && can_clip_members(document, &members);
    }
    groupable_ids(document, ids).is_some_and(|ordered| can_clip_members(document, &ordered))
}

fn execute_make_clipping_mask(
    session: &mut Session,
    ids: Vec<ObjectId>,
    custom_name: Option<String>,
) -> OpResult<ObjectId> {
    if ids.len() == 1 && is_group(&session.document, ids[0]) {
        let id = ids[0];
        let members = group_members(&session.document, id);
        if is_clip_group(&session.document, id) || !can_clip_members(&session.document, &members) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        return set_group_clip(session, id, true, custom_name.as_deref());
    }

    let Some(ordered) = groupable_ids(&session.document, &ids) else {
        return OpResult::Rejected(OpReject::PollFailed);
    };
    if !can_clip_members(&session.document, &ordered) {
        return OpResult::Rejected(OpReject::PollFailed);
    }
    let mask_bounds = ordered
        .iter()
        .rev()
        .find(|&&id| {
            matches!(
                session.document.object_payload(id),
                Some(Payload::Path(path)) if path.is_valid()
            )
        })
        .and_then(|&mask_id| session.document.object_tight_aabb(mask_id));
    let Some(bounds) = mask_bounds.or_else(|| union_tight_aabb(&session.document, &ordered)) else {
        return OpResult::Rejected(OpReject::PollFailed);
    };
    let width = (bounds.max.x - bounds.min.x).max(Group::MIN_EXTENT);
    let height = (bounds.max.y - bounds.min.y).max(Group::MIN_EXTENT);
    let parent = common_parent(&session.document, &ordered);
    let transform = Transform2D {
        translation: Vec2::new(bounds.min.x, bounds.min.y),
        ..Transform2D::IDENTITY
    };
    let mut clip_group = Group::new(width, height);
    clip_group.clip = true;
    let group_name = custom_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Group");
    let Ok(group_id) = session
        .document
        .add_group(group_name, clip_group, transform, parent)
    else {
        return OpResult::Rejected(OpReject::PollFailed);
    };
    let Some(group_state) = session.document.snapshot(group_id) else {
        let _ = session.remove_object(group_id);
        return OpResult::Rejected(OpReject::PollFailed);
    };
    let mut deltas = vec![ObjectDelta::Add {
        id: group_id,
        state: group_state,
    }];
    for &id in &ordered {
        let Some(before) = session.document.object(id).map(|o| o.parent()) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if before == Some(group_id) {
            continue;
        }
        if session.document.set_parent(id, Some(group_id)).is_err() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        deltas.push(ObjectDelta::Parent {
            id,
            before,
            after: Some(group_id),
        });
    }
    session.select_only(group_id);
    session.commit_held(CommittedEdit::Group, deltas);
    OpResult::Done(group_id)
}

impl OneShot for MakeClippingMask {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        can_execute_make_clipping_mask(document, &self.ids)
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        execute_make_clipping_mask(session, self.ids, None)
    }
}

impl OneShot for MakeClippingMaskNamed {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        can_execute_make_clipping_mask(document, &self.ids)
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        execute_make_clipping_mask(session, self.ids, Some(self.name))
    }
}

/// Clears [`Group::clip`] on a Clip Group (members stay grouped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseClippingMask {
    pub id: ObjectId,
}

impl OneShot for ReleaseClippingMask {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        is_clip_group(document, self.id)
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        if !is_clip_group(&session.document, self.id) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        set_group_clip(session, self.id, false, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::VectorPath;
    use crate::ops::{AddObject, NewObject, PathfinderApply, PathfinderOp};
    use crate::session::Session;

    fn place(x: f32, y: f32) -> Transform2D {
        Transform2D {
            translation: Vec2::new(x, y),
            ..Transform2D::IDENTITY
        }
    }

    fn add_rect(session: &mut Session, name: &str, x: f32, y: f32) -> ObjectId {
        let OpResult::Done(id) = session.exec(AddObject {
            name: name.into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: place(x, y),
            parent: None,
        }) else {
            panic!("add {name}");
        };
        id
    }

    #[test]
    fn group_and_ungroup_round_trip_with_undo() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = add_rect(&mut session, "A", 0.0, 0.0);
        let b = add_rect(&mut session, "B", 60.0, 0.0);
        let OpResult::Done(group) = session.exec(GroupObjects { ids: vec![a, b] }) else {
            panic!("group");
        };
        assert!(is_group(session.document(), group));
        assert_eq!(session.document().object(a).unwrap().parent(), Some(group));
        assert_eq!(session.document().object(b).unwrap().parent(), Some(group));
        assert_eq!(session.selection().active(), Some(group));

        assert!(session.undo());
        assert!(session.document().object(group).is_none());
        assert_eq!(session.document().object(a).unwrap().parent(), None);
        assert!(session.redo());
        assert_eq!(session.document().object(a).unwrap().parent(), Some(group));

        let OpResult::Done(children) = session.exec(UngroupObjects { id: group }) else {
            panic!("ungroup");
        };
        assert_eq!(children.len(), 2);
        assert!(session.document().object(group).is_none());
        assert_eq!(session.document().object(a).unwrap().parent(), None);

        assert!(session.undo());
        assert!(is_group(session.document(), group));
        assert_eq!(session.document().object(a).unwrap().parent(), Some(group));
        assert!(session.redo());
        assert!(session.document().object(group).is_none());
    }

    #[test]
    fn pathfinder_expands_grouped_paths() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = add_rect(&mut session, "A", 0.0, 0.0);
        let b = add_rect(&mut session, "B", 20.0, 20.0);
        let OpResult::Done(group) = session.exec(GroupObjects { ids: vec![a, b] }) else {
            panic!("group");
        };
        let OpResult::Done(created) = session.exec(PathfinderApply {
            op: PathfinderOp::Unite,
            ids: vec![group],
        }) else {
            panic!("pathfinder on group");
        };
        assert_eq!(created.len(), 1);
        assert!(session.document().object(group).is_none());
        assert!(session.document().object(a).is_none());
        assert!(session.document().object(b).is_none());
    }

    #[test]
    fn hit_test_promotes_child_to_group() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = add_rect(&mut session, "A", 0.0, 0.0);
        let b = add_rect(&mut session, "B", 60.0, 0.0);
        let OpResult::Done(group) = session.exec(GroupObjects { ids: vec![a, b] }) else {
            panic!("group");
        };
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(group)
        );
    }

    #[test]
    fn make_and_release_clipping_mask_round_trip() {
        use crate::data::{clip_mask_id, is_clip_group};
        use crate::ops::{MakeClippingMask, NewObject, ReleaseClippingMask};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mask = add_rect(&mut session, "Mask", 0.0, 0.0);
        let OpResult::Done(photo) = session.exec(AddObject {
            name: "Photo".into(),
            object: NewObject::Image {
                width: 40.0,
                height: 40.0,
                bytes: b"px".to_vec(),
            },
            transform: place(10.0, 10.0),
            parent: None,
        }) else {
            panic!("add image");
        };
        let OpResult::Done(group) = session.exec(MakeClippingMask {
            ids: vec![mask, photo],
        }) else {
            panic!("make clip");
        };
        assert!(is_clip_group(session.document(), group));
        assert_eq!(clip_mask_id(session.document(), group), Some(mask));
        assert!(session.undo());
        assert!(session.document().object(group).is_none());
        assert_eq!(session.document().object(mask).unwrap().parent(), None);
        assert!(session.redo());
        assert!(is_clip_group(session.document(), group));

        let OpResult::Done(_) = session.exec(ReleaseClippingMask { id: group }) else {
            panic!("release");
        };
        assert!(!is_clip_group(session.document(), group));
        assert!(session.document().object(mask).is_some());
        assert!(session.document().object(photo).is_some());
    }

    #[test]
    fn promote_to_outer_groups_selects_a_clip_once() {
        use crate::data::promote_to_outer_groups;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mask = add_rect(&mut session, "Mask", 0.0, 0.0);
        let photo = add_rect(&mut session, "Photo", 10.0, 10.0);
        let loose = add_rect(&mut session, "Loose", 200.0, 0.0);
        let OpResult::Done(group) = session.exec(MakeClippingMask {
            ids: vec![mask, photo],
        }) else {
            panic!("make clip");
        };
        let promoted = promote_to_outer_groups(session.document(), [mask, photo, group, loose]);
        assert_eq!(promoted, vec![group, loose]);
    }

    #[test]
    fn grouping_nodes_publishes_crossing_wires_and_ungroup_restores_them() {
        use crate::data::{
            MathOp, NodeKind, NodeParams, NodePayload, Payload, SocketDir, SocketKey,
        };
        use crate::shown_on_canvas;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let value = session
            .document_mut()
            .add_node(
                "Value",
                NodePayload::from_params(NodeParams::Value { value: 10.0 }, false),
                place(0.0, 0.0),
                None,
            )
            .unwrap();
        let math = session
            .document_mut()
            .add_node(
                "Math",
                NodePayload::from_params(
                    NodeParams::Math {
                        op: MathOp::Add,
                        a: 1.0,
                        b: 4.0,
                        c: 0.0,
                        clamp: false,
                    },
                    false,
                ),
                place(180.0, 0.0),
                None,
            )
            .unwrap();
        let other = session
            .document_mut()
            .add_node(
                "Math 2",
                NodePayload::new(NodeKind::Math),
                place(180.0, 160.0),
                None,
            )
            .unwrap();
        let output = session
            .document_mut()
            .add_node(
                "Output",
                NodePayload::new(NodeKind::Output),
                place(400.0, 0.0),
                None,
            )
            .unwrap();
        let rect = add_rect(&mut session, "Label", 20.0, 200.0);
        session
            .document_mut()
            .connect(value, SocketKey::VALUE, math, SocketKey::A)
            .unwrap();
        session
            .document_mut()
            .connect(math, SocketKey::RESULT, output, SocketKey::INPUT)
            .unwrap();

        let OpResult::Done(group) = session.exec(GroupNodes {
            ids: vec![math, other, rect],
        }) else {
            panic!("group nodes");
        };
        assert!(is_node_group(session.document(), group));
        assert_eq!(
            session.document().object(math).unwrap().parent(),
            Some(group)
        );
        assert_eq!(session.document().object(rect).unwrap().parent(), None);
        assert!(!shown_on_canvas(session.document(), math, None));
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(math, SocketKey::RESULT),
            Some(crate::ScalarValue::Number(14.0))
        );
        let wires: Vec<_> = session
            .document()
            .iter_connections()
            .map(|(_, connection)| connection)
            .collect();
        let interface = session.document().children(group);
        assert!(interface.iter().any(|id| {
            matches!(
                session.document().object_payload(*id),
                Some(Payload::Node(node)) if matches!(node.params, NodeParams::GroupInput)
            )
        }));
        assert!(interface.iter().any(|id| {
            matches!(
                session.document().object_payload(*id),
                Some(Payload::Node(node)) if matches!(node.params, NodeParams::GroupOutput)
            )
        }));
        assert!(
            wires
                .iter()
                .any(|wire| { wire.from_object == value && wire.to_object == group })
        );
        assert!(
            wires
                .iter()
                .any(|wire| { wire.from_object == group && wire.to_object == output })
        );
        let ports = &session.document().node_group_data(group).unwrap().ports;
        assert!(ports.iter().any(|port| port.dir == SocketDir::In));
        assert!(ports.iter().any(|port| port.dir == SocketDir::Out));

        assert!(session.undo());
        assert_eq!(session.document().object(math).unwrap().parent(), None);
        let wires: Vec<_> = session
            .document()
            .iter_connections()
            .map(|(_, connection)| connection)
            .collect();
        assert!(wires.iter().any(|wire| {
            wire.from_object == value && wire.to_object == math && wire.to_socket == SocketKey::A
        }));
        assert!(wires.iter().any(|wire| {
            wire.from_object == math
                && wire.from_socket == SocketKey::RESULT
                && wire.to_object == output
        }));

        assert!(session.redo());
        let OpResult::Done(children) = session.exec(UngroupObjects { id: group }) else {
            panic!("ungroup");
        };
        assert_eq!(children.len(), 2);
        assert!(session.document().object(group).is_none());
        assert_eq!(session.document().object(math).unwrap().parent(), None);
        let wires: Vec<_> = session
            .document()
            .iter_connections()
            .map(|(_, connection)| connection)
            .collect();
        assert!(
            wires
                .iter()
                .any(|wire| { wire.from_object == value && wire.to_object == math })
        );
        assert!(
            wires
                .iter()
                .any(|wire| { wire.from_object == math && wire.to_object == output })
        );
    }
}
