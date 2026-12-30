//! Node group membership, exposed ports, and the wires that cross the boundary.
//!
//! Members are children of the group object. A pinned input is a group input bound to a
//! member socket. A published output is a group output bound to a member socket. A wire
//! from a member to an object outside the group publishes that output and lands on the group.

use std::collections::HashSet;

use crate::ObjectId;
use crate::data::document::{Document, DocumentError};
use crate::data::node_payload::{
    GroupPort, GroupPortNumberConfig, GroupPortValue, NodeGroupData, NodeParams, TILE_COUNT_MAX,
};
use crate::data::nodes::{SocketDef, SocketDir, SocketKey, SocketType};
use crate::data::payload::Payload;

pub fn is_node_group(document: &Document, id: ObjectId) -> bool {
    matches!(
        document.object_payload(id),
        Some(Payload::Node(node)) if matches!(node.params, NodeParams::NodeGroup(_))
    )
}

/// Nearest parent that is a node group.
pub fn nearest_node_group_parent(document: &Document, id: ObjectId) -> Option<ObjectId> {
    let parent = document.object(id)?.parent()?;
    is_node_group(document, parent).then_some(parent)
}

/// Outermost node-group ancestor, not including `id` itself.
pub fn outermost_node_group(document: &Document, id: ObjectId) -> Option<ObjectId> {
    let mut found = None;
    let mut current = document.object(id).and_then(|object| object.parent());
    for _ in 0..64 {
        let Some(parent) = current else {
            break;
        };
        if is_node_group(document, parent) {
            found = Some(parent);
        }
        current = document.object(parent).and_then(|object| object.parent());
    }
    found
}

/// True when `id` should paint and hit while `isolated` is the open edit scope.
pub fn shown_on_canvas(document: &Document, id: ObjectId, isolated: Option<ObjectId>) -> bool {
    if is_node_group(document, id) && isolated == Some(id) {
        return false;
    }
    match nearest_node_group_parent(document, id) {
        Some(parent) => isolated == Some(parent),
        None => true,
    }
}

/// True when `id` is a root-level [`Payload::Flow`] whose attached targets all belong to `scope`.
///
/// Flows always live at the document root, so group isolation checks their targets instead
/// of `Object::parent`. Strict descendant checks keep external flows attached to the group's
/// own outer frame out of the group's edit scope.
pub(crate) fn flow_in_edit_scope(document: &Document, id: ObjectId, scope: ObjectId) -> bool {
    let Some(Payload::Flow(flow)) = document.object_payload_ref(id) else {
        return false;
    };
    let mut targets = flow.targets().peekable();
    targets.peek().is_some()
        && targets.all(|target| {
            if is_node_group(document, scope) {
                nearest_node_group_parent(document, target) == Some(scope)
            } else {
                crate::data::is_descendant_of_group(document, target, scope)
            }
        })
}

/// Foreground of group isolation.
///
/// Canvas groups keep their subtree (plus flows linking members inside the group). A node group
/// keeps its own members in front. Every other object stays on the canvas (`shown_on_canvas`) and
/// paints behind the isolation backdrop.
pub fn in_edit_scope(document: &Document, id: ObjectId, scope: ObjectId) -> bool {
    if flow_in_edit_scope(document, id, scope) {
        return true;
    }
    if is_node_group(document, scope) {
        return nearest_node_group_parent(document, id) == Some(scope);
    }
    crate::data::is_in_group_subtree(document, id, scope)
}

/// Breadcrumb from the outermost container to `id`, including canvas groups and node groups.
pub fn edit_scope_chain(document: &Document, id: ObjectId) -> Vec<ObjectId> {
    if !crate::data::is_group(document, id) && !is_node_group(document, id) {
        return Vec::new();
    }
    let mut parents = Vec::new();
    let mut current = document.object(id).and_then(|object| object.parent());
    for _ in 0..64 {
        let Some(parent) = current else {
            break;
        };
        if crate::data::is_group(document, parent) || is_node_group(document, parent) {
            parents.push(parent);
            current = document.object(parent).and_then(|object| object.parent());
        } else {
            break;
        }
    }
    parents.reverse();
    parents.push(id);
    parents
}

/// Direct children of a node group, including nested group cards.
pub fn node_group_members(document: &Document, group: ObjectId) -> Vec<ObjectId> {
    if !is_node_group(document, group) {
        return Vec::new();
    }
    document.children(group)
}

impl Document {
    pub(crate) fn node_group_data(&self, id: ObjectId) -> Option<NodeGroupData> {
        match self.object_payload(id)? {
            Payload::Node(node) => match node.params {
                NodeParams::NodeGroup(data) => Some(data),
                _ => None,
            },
            _ => None,
        }
    }

    fn object_key_string(&self, id: ObjectId) -> Option<String> {
        Some(self.object(id)?.key().to_string())
    }

    /// Group that a wire from `from` to `to` would leave. `None` when both ends stay inside.
    pub(crate) fn crossing_out_of_group(&self, from: ObjectId, to: ObjectId) -> Option<ObjectId> {
        let group = nearest_node_group_parent(self, from)?;
        if self.is_inside_node_group(to, group) {
            None
        } else {
            Some(group)
        }
    }

    fn is_inside_node_group(&self, id: ObjectId, group: ObjectId) -> bool {
        if id == group {
            return true;
        }
        let mut current = Some(id);
        for _ in 0..64 {
            let Some(cursor) = current else {
                return false;
            };
            if cursor == group {
                return true;
            }
            current = self.object(cursor).and_then(|object| object.parent());
        }
        false
    }

    /// Direct `GroupInput` and `GroupOutput` child nodes of `group`.
    pub fn group_interface_nodes(&self, group: ObjectId) -> (Vec<ObjectId>, Vec<ObjectId>) {
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        for child in self.children(group) {
            if let Some(Payload::Node(node)) = self.object_payload(child) {
                match node.params {
                    NodeParams::GroupInput => inputs.push(child),
                    NodeParams::GroupOutput => outputs.push(child),
                    _ => {}
                }
            }
        }
        (inputs, outputs)
    }

    /// Sockets of a Group Input or Group Output node, taken from the parent group's ports.
    pub(crate) fn interface_sockets(&self, id: ObjectId) -> Option<Vec<SocketDef>> {
        let Payload::Node(node) = self.object_payload(id)? else {
            return None;
        };
        let (socket_dir, port_dir) = match node.params {
            NodeParams::GroupInput => (SocketDir::Out, SocketDir::In),
            NodeParams::GroupOutput => (SocketDir::In, SocketDir::Out),
            _ => return None,
        };
        let Some(group) = nearest_node_group_parent(self, id) else {
            return Some(Vec::new());
        };
        let Some(data) = self.node_group_data(group) else {
            return Some(Vec::new());
        };
        Some(
            data.ports
                .iter()
                .filter(|port| port.dir == port_dir)
                .map(|port| SocketDef {
                    key: port.key,
                    ty: port.ty,
                    dir: socket_dir,
                    multi: false,
                    mask: socket_dir == SocketDir::In
                        && matches!(port.ty, SocketType::Number | SocketType::Vec2)
                        && port.number.mask,
                    handle_tag: None,
                })
                .collect(),
        )
    }

    /// Resolves `(object, socket)` across `NodeGroup`, `GroupInput`, and `GroupOutput`
    /// portals to the real underlying source `(object, socket)`.
    ///
    /// For an unwired `NodeGroup` input with an inline default (`Number`, `Bool`, `Text`,
    /// `Color`, `Vec2`), returns `(group_id, port_key)` so evaluators can read its default.
    /// For a disconnected media/object group port, returns `None`.
    /// Evaluates the boolean condition input of an `IfElse` node, using `fallback` if unwired.
    pub fn eval_if_else_condition(&self, id: ObjectId, fallback: bool) -> bool {
        let mut stack = HashSet::new();
        self.eval_if_else_condition_inner(id, fallback, &mut stack)
    }

    pub(crate) fn eval_if_else_condition_inner(
        &self,
        id: ObjectId,
        fallback: bool,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> bool {
        if !stack.insert((id, SocketKey::CONDITION)) {
            return fallback;
        }
        let result = (|| {
            let Some((_, conn)) = self.connection_to_input(id, SocketKey::CONDITION) else {
                return fallback;
            };
            let Some((from_object, from_socket)) =
                self.resolve_output_portal(conn.from_object, conn.from_socket)
            else {
                return fallback;
            };
            match self.eval_lightweight_inner(from_object, from_socket, stack) {
                Some(crate::ScalarValue::Bool(v)) => v,
                Some(crate::ScalarValue::Number(n)) => n.abs() > 1e-4,
                _ => fallback,
            }
        })();
        stack.remove(&(id, SocketKey::CONDITION));
        result
    }

    pub fn resolve_output_portal(
        &self,
        mut object: ObjectId,
        mut socket: SocketKey,
    ) -> Option<(ObjectId, SocketKey)> {
        let mut visited = HashSet::new();
        for _ in 0..32 {
            if !visited.insert((object, socket)) {
                return None;
            }
            let payload = self.object_payload(object)?;
            match payload {
                Payload::Node(node) => match &node.params {
                    NodeParams::NodeGroup(data) => {
                        let port = data.port(socket)?;
                        if port.dir == SocketDir::Out {
                            let (_, outputs) = self.group_interface_nodes(object);
                            let mut wired = None;
                            for out_id in &outputs {
                                if let Some((_, conn)) = self.connection_to_input(*out_id, socket) {
                                    wired = Some((conn.from_object, conn.from_socket));
                                    break;
                                }
                            }
                            if let Some((next_obj, next_sock)) = wired {
                                object = next_obj;
                                socket = next_sock;
                                continue;
                            }
                            if outputs.is_empty() && !port.member_key.is_empty() {
                                let member = self.object_by_key(&port.member_key)?;
                                object = member;
                                socket = port.socket;
                                continue;
                            }
                            return None;
                        } else {
                            if let Some((_, conn)) = self.connection_to_input(object, socket) {
                                object = conn.from_object;
                                socket = conn.from_socket;
                                continue;
                            }
                            if port.has_inline_value() {
                                return Some((object, socket));
                            }
                            return None;
                        }
                    }
                    NodeParams::GroupInput => {
                        let group = nearest_node_group_parent(self, object)?;
                        object = group;
                        continue;
                    }
                    NodeParams::GroupOutput => {
                        let (_, conn) = self.connection_to_input(object, socket)?;
                        object = conn.from_object;
                        socket = conn.from_socket;
                        continue;
                    }
                    NodeParams::Reroute if socket == SocketKey::OUTPUT => {
                        let (_, conn) = self.connection_to_input(object, SocketKey::INPUT)?;
                        object = conn.from_object;
                        socket = conn.from_socket;
                        continue;
                    }
                    NodeParams::IfElse {
                        data_type,
                        condition,
                        ..
                    } if socket == SocketKey::RESULT => {
                        let cond = self.eval_if_else_condition(object, *condition);
                        let branch = if cond {
                            SocketKey::TRUE
                        } else {
                            SocketKey::FALSE
                        };
                        if let Some((_, conn)) = self.connection_to_input(object, branch) {
                            object = conn.from_object;
                            socket = conn.from_socket;
                            continue;
                        }
                        if matches!(
                            data_type,
                            SocketType::Number
                                | SocketType::Bool
                                | SocketType::Text
                                | SocketType::Color
                                | SocketType::Vec2
                        ) {
                            return Some((object, socket));
                        }
                        return None;
                    }
                    _ => return Some((object, socket)),
                },
                _ => return Some((object, socket)),
            }
        }
        None
    }

    /// The wire that feeds `socket`, following `GroupInput`, `GroupOutput`, and `NodeGroup` portals.
    ///
    /// An unwired Group Input port with an inline default yields `(group_id, port_key)`.
    /// An unwired media/object port yields `None` so the node keeps its fallback or reports missing.
    pub fn effective_input(
        &self,
        id: ObjectId,
        socket: SocketKey,
    ) -> Option<(ObjectId, SocketKey)> {
        if let Some((_, conn)) = self.connection_to_input(id, socket) {
            return self.resolve_output_portal(conn.from_object, conn.from_socket);
        }
        if let Some(group) = nearest_node_group_parent(self, id) {
            let (inputs, _) = self.group_interface_nodes(group);
            if inputs.is_empty()
                && let Some(member_key) = self.object_key_string(id)
                && let Some(data) = self.node_group_data(group)
                && let Some(port) = data.binding(&member_key, socket, SocketDir::In)
            {
                return self.resolve_output_portal(group, port.key);
            }
        }
        None
    }

    /// Every input feed of `id`, resolved through `GroupInput`, `GroupOutput`, and `NodeGroup` portals.
    pub fn input_feeds(&self, id: ObjectId) -> Vec<(SocketKey, ObjectId, SocketKey)> {
        let mut wired = HashSet::new();
        let mut feeds = Vec::new();
        for (_, conn) in self.connections_to(id) {
            wired.insert(conn.to_socket);
            if let Some((object, socket)) =
                self.resolve_output_portal(conn.from_object, conn.from_socket)
            {
                feeds.push((conn.to_socket, object, socket));
            }
        }
        if let Some(group) = nearest_node_group_parent(self, id) {
            let (inputs, _) = self.group_interface_nodes(group);
            if inputs.is_empty()
                && let Some(member_key) = self.object_key_string(id)
                && let Some(data) = self.node_group_data(group)
            {
                for port in &data.ports {
                    if port.dir != SocketDir::In
                        || port.member_key != member_key
                        || wired.contains(&port.socket)
                    {
                        continue;
                    }
                    if let Some((object, socket)) = self.resolve_output_portal(group, port.key) {
                        feeds.push((port.socket, object, socket));
                    }
                }
            }
        }
        feeds
    }

    pub(crate) fn flow_sources(&self, id: ObjectId) -> Vec<ObjectId> {
        let mut sources = Vec::new();
        for (_, object, _) in self.input_feeds(id) {
            sources.push(object);
        }
        // Include raw upstream `IfElse` nodes so dirty-tracking signatures invalidate when
        // an `IfElse` node's condition or inline branch value changes (even though
        // `input_feeds` resolves straight through to the active branch for lazy evaluation).
        for (_, conn) in self.connections_to(id) {
            if matches!(
                self.object_payload(conn.from_object),
                Some(Payload::Node(node))
                    if matches!(node.params, NodeParams::IfElse { .. } | NodeParams::Reroute)
            ) {
                sources.push(conn.from_object);
            }
        }
        if matches!(
            self.object_payload(id),
            Some(Payload::Node(node)) if matches!(node.params, NodeParams::Reroute)
        ) && let Some((_, conn)) = self.connection_to_input(id, SocketKey::INPUT)
        {
            sources.push(conn.from_object);
            if let Some((resolved, _)) =
                self.resolve_output_portal(conn.from_object, conn.from_socket)
            {
                sources.push(resolved);
            }
        }
        if let Some(Payload::Node(node)) = self.object_payload(id)
            && let NodeParams::IfElse { condition, .. } = node.params
        {
            let cond_val = self.eval_if_else_condition(id, condition);
            let active_branch = if cond_val {
                SocketKey::TRUE
            } else {
                SocketKey::FALSE
            };
            sources.clear();
            if let Some((_, conn)) = self.connection_to_input(id, SocketKey::CONDITION) {
                sources.push(conn.from_object);
                if let Some((resolved, _)) =
                    self.resolve_output_portal(conn.from_object, conn.from_socket)
                {
                    sources.push(resolved);
                }
            }
            if let Some((_, conn)) = self.connection_to_input(id, active_branch) {
                sources.push(conn.from_object);
                if let Some((resolved, _)) =
                    self.resolve_output_portal(conn.from_object, conn.from_socket)
                {
                    sources.push(resolved);
                }
            }
        }
        if let Some(data) = self.node_group_data(id) {
            let (_, outputs) = self.group_interface_nodes(id);
            for out_id in outputs {
                sources.push(out_id);
            }
            for port in &data.ports {
                if port.dir == SocketDir::Out
                    && let Some((src, _)) = self.resolve_output_portal(id, port.key)
                {
                    sources.push(src);
                }
            }
        }
        if matches!(
            self.object_payload(id),
            Some(Payload::Node(node)) if matches!(node.params, NodeParams::GroupInput)
        ) && let Some(group) = nearest_node_group_parent(self, id)
        {
            sources.push(group);
            for (_, conn) in self.connections_to(group) {
                sources.push(conn.from_object);
                if let Some((resolved, _)) =
                    self.resolve_output_portal(conn.from_object, conn.from_socket)
                {
                    sources.push(resolved);
                }
            }
        }
        sources.sort_by_key(|id| (id.index(), id.generation()));
        sources.dedup();
        sources
    }

    pub(crate) fn flow_targets(&self, id: ObjectId) -> Vec<ObjectId> {
        let mut targets = Vec::new();
        for (_, conn) in self.connections_from(id) {
            targets.push(conn.to_object);
            if is_node_group(self, conn.to_object) {
                let (inputs, _) = self.group_interface_nodes(conn.to_object);
                if !inputs.is_empty() {
                    for gi in inputs {
                        targets.push(gi);
                        for (_, gi_conn) in self.connections_from(gi) {
                            if gi_conn.from_socket == conn.to_socket {
                                targets.push(gi_conn.to_object);
                            }
                        }
                    }
                } else if let Some(data) = self.node_group_data(conn.to_object)
                    && let Some(port) = data.port(conn.to_socket)
                    && port.dir == SocketDir::In
                    && !port.member_key.is_empty()
                    && let Some(member) = self.object_by_key(&port.member_key)
                {
                    targets.push(member);
                }
            } else if matches!(
                self.object_payload(conn.to_object),
                Some(Payload::Node(node)) if matches!(node.params, NodeParams::GroupOutput)
            ) && let Some(group) = nearest_node_group_parent(self, conn.to_object)
            {
                targets.push(group);
                for (_, ext) in self.connections_from(group) {
                    if ext.from_socket == conn.to_socket {
                        targets.push(ext.to_object);
                    }
                }
            }
        }
        if let Some(group) = nearest_node_group_parent(self, id) {
            let (_, outputs) = self.group_interface_nodes(group);
            if outputs.is_empty()
                && let Some(member_key) = self.object_key_string(id)
                && let Some(data) = self.node_group_data(group)
            {
                for port in &data.ports {
                    if port.dir == SocketDir::Out && port.member_key == member_key {
                        targets.push(group);
                        for (_, conn) in self.connections_from(group) {
                            if conn.from_socket == port.key {
                                targets.push(conn.to_object);
                            }
                        }
                    }
                }
            }
        }
        targets.sort_by_key(|id| (id.index(), id.generation()));
        targets.dedup();
        targets
    }

    /// Toggles a pin or a published output for `socket` on `member`.
    pub fn toggled_group_params(
        &self,
        group: ObjectId,
        member: ObjectId,
        socket: SocketKey,
    ) -> Option<NodeParams> {
        if nearest_node_group_parent(self, member) != Some(group) {
            return None;
        }
        let member_key = self.object_key_string(member)?;
        let def = self
            .get_socket(member, socket, SocketDir::In)
            .or_else(|| self.get_socket(member, socket, SocketDir::Out))?;
        let mut data = self.node_group_data(group)?;
        if let Some(index) = data
            .ports
            .iter()
            .position(|port| port.binding_matches(&member_key, socket, def.dir))
        {
            data.ports.remove(index);
            return Some(NodeParams::NodeGroup(data));
        }
        if def.dir == SocketDir::In
            && let Some((_, conn)) = self.connection_to_input(member, socket)
        {
            let is_gi = matches!(
                self.object_payload(conn.from_object),
                Some(Payload::Node(n)) if matches!(n.params, NodeParams::GroupInput)
            );
            if is_gi
                && let Some(index) = data
                    .ports
                    .iter()
                    .position(|port| port.dir == SocketDir::In && port.key == conn.from_socket)
            {
                data.ports.remove(index);
                return Some(NodeParams::NodeGroup(data));
            }
            return None;
        }
        if def.dir == SocketDir::Out {
            for (_, conn) in self.connections_from(member) {
                if conn.from_socket != socket {
                    continue;
                }
                let is_go = matches!(
                    self.object_payload(conn.to_object),
                    Some(Payload::Node(n)) if matches!(n.params, NodeParams::GroupOutput)
                );
                if is_go
                    && let Some(index) = data
                        .ports
                        .iter()
                        .position(|port| port.dir == SocketDir::Out && port.key == conn.to_socket)
                {
                    data.ports.remove(index);
                    return Some(NodeParams::NodeGroup(data));
                }
            }
        }
        let key = data.alloc_key()?;
        let mut port = GroupPort::new_custom(key, def.key.display_label(), def.ty, def.dir);
        port.member_key = member_key;
        port.socket = socket;
        port.number.mask = def.dir == SocketDir::In
            && matches!(def.ty, SocketType::Number | SocketType::Vec2)
            && def.mask;
        if def.dir == SocketDir::In {
            configure_port_from_member(self, member, socket, &mut port);
        }
        data.ports.push(port);
        Some(NodeParams::NodeGroup(data))
    }

    pub(crate) fn ensure_output_port(
        &mut self,
        group: ObjectId,
        member: ObjectId,
        socket: SocketKey,
    ) -> Result<SocketKey, DocumentError> {
        if nearest_node_group_parent(self, member) != Some(group) {
            return Err(DocumentError::MissingObject(member));
        }
        let member_key = self
            .object_key_string(member)
            .ok_or(DocumentError::MissingObject(member))?;
        let def = self
            .get_socket(member, socket, SocketDir::Out)
            .ok_or(DocumentError::UnknownSocket)?;
        let mut data = self
            .node_group_data(group)
            .ok_or(DocumentError::MissingObject(group))?;
        if let Some(port) = data.binding(&member_key, socket, SocketDir::Out) {
            return Ok(port.key);
        }
        let key = data.alloc_key().ok_or(DocumentError::UnknownSocket)?;
        let mut port = GroupPort::new_custom(key, socket.display_label(), def.ty, SocketDir::Out);
        port.member_key = member_key;
        port.socket = socket;
        data.ports.push(port);
        let Some(Payload::Node(mut node)) = self.object_payload(group) else {
            return Err(DocumentError::MissingObject(group));
        };
        node.params = NodeParams::NodeGroup(data);
        if !self.replace_payload(group, Payload::Node(node)) {
            return Err(DocumentError::MissingObject(group));
        }
        Ok(key)
    }

    pub(crate) fn can_leave_group(
        &self,
        from: ObjectId,
        from_socket: SocketKey,
        to: ObjectId,
        to_socket: SocketKey,
    ) -> bool {
        let Some(_from_def) = self.get_socket(from, from_socket, SocketDir::Out) else {
            return false;
        };
        let Some(to_def) = self.get_socket(to, to_socket, SocketDir::In) else {
            return false;
        };
        if !self.sockets_compatible_for_link(from, from_socket, to, to_socket) {
            return false;
        }
        if !to_def.multi && self.is_driven(to, to_socket) {
            return false;
        }
        !self.reaches(to, from)
    }

    /// Detaches member bindings whose member was deleted, keeping custom/shared interface ports intact.
    pub(crate) fn prune_group_ports_targeting(&mut self, id: ObjectId) {
        let Some(key) = self.object_key_string(id) else {
            return;
        };
        let Some(group) = nearest_node_group_parent(self, id) else {
            return;
        };
        let Some(mut data) = self.node_group_data(group) else {
            return;
        };
        let mut changed = false;
        for port in &mut data.ports {
            if port.member_key == key {
                port.member_key.clear();
                changed = true;
            }
        }
        if !changed {
            return;
        }
        let Some(Payload::Node(mut node)) = self.object_payload(group) else {
            return;
        };
        node.params = NodeParams::NodeGroup(data);
        let _ = self.replace_payload(group, Payload::Node(node));
    }

    /// Points cloned group ports at cloned members while keeping custom interface ports intact.
    pub fn retarget_cloned_group_ports(
        &mut self,
        map: &std::collections::HashMap<ObjectId, ObjectId>,
    ) {
        let groups: Vec<ObjectId> = map
            .values()
            .copied()
            .filter(|id| is_node_group(self, *id))
            .collect();
        for group in groups {
            let Some(mut data) = self.node_group_data(group) else {
                continue;
            };
            for port in &mut data.ports {
                if port.member_key.is_empty() {
                    continue;
                }
                if let Some(member) = self.object_by_key(&port.member_key)
                    && let Some(&cloned) = map.get(&member)
                    && let Some(cloned_key) = self.object_key_string(cloned)
                {
                    port.member_key = cloned_key;
                } else {
                    port.member_key.clear();
                }
            }
            let Some(Payload::Node(mut node)) = self.object_payload(group) else {
                continue;
            };
            node.params = NodeParams::NodeGroup(data);
            let _ = self.replace_payload(group, Payload::Node(node));
        }
    }
}

fn configure_port_from_member(
    doc: &Document,
    member: ObjectId,
    socket: SocketKey,
    port: &mut GroupPort,
) {
    let Some(Payload::Node(node)) = doc.object_payload(member) else {
        return;
    };
    let set_num = |port: &mut GroupPort,
                   val: f32,
                   min: f32,
                   max: f32,
                   step: f32,
                   precision: u8,
                   unit: &str,
                   slider: bool,
                   integer: bool| {
        port.default_value = GroupPortValue::Number(val);
        port.number = GroupPortNumberConfig {
            min,
            max,
            step,
            precision,
            unit: unit.to_string(),
            slider,
            integer,
            mask: port.number.mask,
        };
    };
    match &node.params {
        NodeParams::Invert { amount } if socket == SocketKey::AMOUNT => {
            set_num(port, *amount, 0.0, 100.0, 1.0, 0, "%", true, false);
        }
        NodeParams::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        } => match socket {
            s if s == SocketKey::IN_BLACK => {
                set_num(port, *in_black, 0.0, 255.0, 1.0, 0, "", false, false)
            }
            s if s == SocketKey::IN_WHITE => {
                set_num(port, *in_white, 0.0, 255.0, 1.0, 0, "", false, false)
            }
            s if s == SocketKey::GAMMA => {
                set_num(port, *gamma, 0.01, 10.0, 0.05, 2, "", false, false)
            }
            s if s == SocketKey::OUT_BLACK => {
                set_num(port, *out_black, 0.0, 255.0, 1.0, 0, "", false, false)
            }
            s if s == SocketKey::OUT_WHITE => {
                set_num(port, *out_white, 0.0, 255.0, 1.0, 0, "", false, false)
            }
            _ => {}
        },
        NodeParams::ColorRamp(ramp) if socket == SocketKey::FACTOR => {
            set_num(port, ramp.factor, 0.0, 1.0, 0.01, 2, "", true, false)
        }
        NodeParams::Hsl {
            hue,
            saturation,
            lightness,
        } => match socket {
            s if s == SocketKey::HUE => {
                set_num(port, *hue, -180.0, 180.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::SATURATION => {
                set_num(port, *saturation, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::LIGHTNESS => {
                set_num(port, *lightness, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            _ => {}
        },
        NodeParams::Threshold { threshold } if socket == SocketKey::THRESHOLD => {
            set_num(port, *threshold, 0.0, 255.0, 1.0, 0, "", true, false);
        }
        NodeParams::ImageToAscii(opts) => match socket {
            s if s == SocketKey::WIDTH => {
                set_num(port, opts.width as f32, 4.0, 200.0, 1.0, 0, "cols", true, true)
            }
            s if s == SocketKey::BRIGHTNESS => {
                set_num(port, opts.brightness, -1.0, 1.0, 0.02, 2, "", true, false)
            }
            s if s == SocketKey::CONTRAST => {
                set_num(port, opts.contrast, -1.0, 1.0, 0.02, 2, "", true, false)
            }
            s if s == SocketKey::THRESHOLD => {
                set_num(port, opts.threshold, 0.0, 1.0, 0.02, 2, "", true, false)
            }
            _ => {}
        },
        NodeParams::ChromaKey {
            similarity,
            smoothness,
            spill,
            clip_black,
            clip_white,
            choke,
            feather,
            invert_matte,
            ..
        } => match socket {
            s if s == SocketKey::SIMILARITY => {
                set_num(port, *similarity, 0.0, 100.0, 0.5, 1, "%", true, false)
            }
            s if s == SocketKey::SMOOTHNESS => {
                set_num(port, *smoothness, 0.0, 100.0, 0.5, 1, "%", true, false)
            }
            s if s == SocketKey::SPILL => {
                set_num(port, *spill, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            s if s == SocketKey::CLIP_BLACK => {
                set_num(port, *clip_black, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            s if s == SocketKey::CLIP_WHITE => {
                set_num(port, *clip_white, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            s if s == SocketKey::CHOKE => {
                set_num(port, *choke, -16.0, 16.0, 0.5, 1, "px", true, false)
            }
            s if s == SocketKey::FEATHER => {
                set_num(port, *feather, 0.0, 32.0, 0.5, 1, "px", true, false)
            }
            s if s == SocketKey::INVERT_MATTE => {
                port.default_value = GroupPortValue::Bool(*invert_matte);
            }
            _ => {}
        },
        NodeParams::Filters { radius, .. } if socket == SocketKey::RADIUS => {
            set_num(port, *radius, 0.0, 64.0, 0.5, 1, "", true, false);
        }
        NodeParams::Light(p) => match socket {
            s if s == SocketKey::EXPOSURE => {
                set_num(port, p.exposure, -5.0, 5.0, 0.05, 2, "EV", true, false)
            }
            s if s == SocketKey::CONTRAST => {
                set_num(port, p.contrast, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::HIGHLIGHTS => {
                set_num(port, p.highlights, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::SHADOWS => {
                set_num(port, p.shadows, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::WHITES => {
                set_num(port, p.whites, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::BLACKS => {
                set_num(port, p.blacks, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::WhiteBalance(p) => match socket {
            s if s == SocketKey::TEMPERATURE => {
                set_num(port, p.temperature, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::TINT => {
                set_num(port, p.tint, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::VIBRANCE => {
                set_num(port, p.vibrance, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::SATURATION => {
                set_num(port, p.saturation, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::Presence(p) => match socket {
            s if s == SocketKey::TEXTURE => {
                set_num(port, p.texture, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::CLARITY => {
                set_num(port, p.clarity, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::DEHAZE => {
                set_num(port, p.dehaze, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::Vignette(p) => match socket {
            s if s == SocketKey::AMOUNT => {
                set_num(port, p.amount, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::MIDPOINT => {
                set_num(port, p.midpoint, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::ROUNDNESS => {
                set_num(port, p.roundness, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::FEATHER => {
                set_num(port, p.feather, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::HIGHLIGHTS => {
                set_num(port, p.highlights, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::CENTER_X => {
                set_num(port, p.center_x, 0.0, 1.0, 0.01, 2, "", true, false)
            }
            s if s == SocketKey::CENTER_Y => {
                set_num(port, p.center_y, 0.0, 1.0, 0.01, 2, "", true, false)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::FilmGrain(p) => match socket {
            s if s == SocketKey::AMOUNT => {
                set_num(port, p.amount, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::SIZE => {
                set_num(port, p.size, 1.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::ROUGHNESS => {
                set_num(port, p.roughness, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::SEED => {
                set_num(port, p.seed as f32, -9999.0, 9999.0, 1.0, 0, "", false, true)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::Glow(p) => match socket {
            s if s == SocketKey::AMOUNT => {
                set_num(port, p.amount, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::THRESHOLD => {
                set_num(port, p.threshold, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::RADIUS => {
                set_num(port, p.radius, 1.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::SPREAD => {
                set_num(port, p.spread, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::HALATION => {
                set_num(port, p.halation, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::ToneCurve(p) if socket == SocketKey::STRENGTH => {
            set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false);
        }
        NodeParams::ColorMixer(p) if socket == SocketKey::STRENGTH => {
            set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false);
        }
        NodeParams::ColorGrading(p) => match socket {
            s if s == SocketKey::BLENDING => {
                set_num(port, p.blending, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::BALANCE => {
                set_num(port, p.balance, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::Sharpen(p) => match socket {
            s if s == SocketKey::AMOUNT => {
                set_num(port, p.amount, 0.0, 150.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::RADIUS => {
                set_num(port, p.radius, 0.5, 5.0, 0.1, 1, "", true, false)
            }
            s if s == SocketKey::DETAIL => {
                set_num(port, p.detail, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::MASKING => {
                set_num(port, p.masking, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::Denoise(p) => match socket {
            s if s == SocketKey::LUMINANCE_NR => {
                set_num(port, p.luminance, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::COLOR_NR => {
                set_num(port, p.color, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::DETAIL => {
                set_num(port, p.detail, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::Lut3d(p) => match socket {
            s if s == SocketKey::INTENSITY => {
                set_num(port, p.intensity, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            s if s == SocketKey::STRENGTH => {
                set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false)
            }
            _ => {}
        },
        NodeParams::CropStraighten(p) if socket == SocketKey::STRAIGHTEN => {
            set_num(port, p.straighten, -45.0, 45.0, 0.1, 1, "°", true, false);
        }
        NodeParams::LensCorrection(p) => match socket {
            s if s == SocketKey::DISTORTION => {
                set_num(port, p.distortion, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::CHROMATIC_ABERRATION => {
                set_num(port, p.chromatic_aberration, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::VERTICAL => {
                set_num(port, p.vertical, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::HORIZONTAL => {
                set_num(port, p.horizontal, -100.0, 100.0, 1.0, 0, "", true, false)
            }
            _ => {}
        },
        NodeParams::Offset(p) => match socket {
            s if s == SocketKey::OFFSET_X => {
                set_num(port, p.offset_x, -4096.0, 4096.0, 1.0, 0, "px", false, false)
            }
            s if s == SocketKey::OFFSET_Y => {
                set_num(port, p.offset_y, -4096.0, 4096.0, 1.0, 0, "px", false, false)
            }
            _ => {}
        },
        NodeParams::PhotoMask(p) => match socket {
            s if s == SocketKey::FEATHER => {
                set_num(port, p.feather, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::TOLERANCE => {
                set_num(port, p.tolerance, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            s if s == SocketKey::SOFTNESS => {
                set_num(port, p.softness, 0.0, 100.0, 1.0, 0, "", true, false)
            }
            _ => {}
        },
        NodeParams::BlackAndWhite(p) if socket == SocketKey::STRENGTH => {
            set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false);
        }
        NodeParams::ColorCalibration(p) if socket == SocketKey::STRENGTH => {
            set_num(port, p.strength, 0.0, 100.0, 1.0, 0, "%", true, false);
        }
        NodeParams::ResizeImage { width, height, .. } => match socket {
            s if s == SocketKey::OUT_W => {
                set_num(port, *width as f32, 1.0, 16_384.0, 1.0, 0, "", false, true)
            }
            s if s == SocketKey::OUT_H => {
                set_num(port, *height as f32, 1.0, 16_384.0, 1.0, 0, "", false, true)
            }
            _ => {}
        },
        NodeParams::BlendingEffect { layers } if socket.blend_layer_opacity_index().is_some() => {
            let opacity = socket
                .blend_layer_opacity_index()
                .and_then(|idx| layers.get(idx))
                .map(|layer| layer.opacity)
                .unwrap_or(100.0);
            set_num(port, opacity, 0.0, 100.0, 1.0, 0, "%", true, false);
        }
        NodeParams::Mix { factor } if socket == SocketKey::FACTOR => {
            set_num(port, *factor, 0.0, 100.0, 1.0, 0, "%", true, false);
        }
        NodeParams::DepthOfField { focus, size, .. } => match socket {
            s if s == SocketKey::FOCUS => {
                set_num(port, *focus, 0.0, 1.0, 0.01, 2, "", true, false)
            }
            s if s == SocketKey::SIZE => {
                set_num(port, *size, 0.0, 128.0, 0.5, 1, "", true, false)
            }
            _ => {}
        },
        NodeParams::Transform {
            x,
            y,
            rotation,
            scale,
        } => match socket {
            s if s == SocketKey::X => {
                set_num(port, *x, -16_384.0, 16_384.0, 1.0, 1, "", false, false)
            }
            s if s == SocketKey::Y => {
                set_num(port, *y, -16_384.0, 16_384.0, 1.0, 1, "", false, false)
            }
            s if s == SocketKey::ROTATION => {
                set_num(port, *rotation, -3_600.0, 3_600.0, 1.0, 1, "°", false, false)
            }
            s if s == SocketKey::SCALE => set_num(port, *scale, 0.01, 64.0, 0.1, 2, "", false, false),
            _ => {}
        },
        NodeParams::Tile {
            columns,
            rows,
            offset_x,
            offset_y,
            ..
        } => match socket {
            s if s == SocketKey::COLUMNS => {
                set_num(port, *columns as f32, 1.0, TILE_COUNT_MAX as f32, 1.0, 0, "", false, true)
            }
            s if s == SocketKey::ROWS => {
                set_num(port, *rows as f32, 1.0, TILE_COUNT_MAX as f32, 1.0, 0, "", false, true)
            }
            s if s == SocketKey::OFFSET_X => {
                set_num(port, *offset_x, -1.0, 1.0, 0.05, 2, "", true, false)
            }
            s if s == SocketKey::OFFSET_Y => {
                set_num(port, *offset_y, -1.0, 1.0, 0.05, 2, "", true, false)
            }
            _ => {}
        },
        NodeParams::Math { a, b, c, .. } => match socket {
            s if s == SocketKey::A => {
                set_num(port, *a, -10_000.0, 10_000.0, 0.5, 2, "", false, false);
                port.number.mask = true;
            }
            s if s == SocketKey::B => {
                set_num(port, *b, -10_000.0, 10_000.0, 0.5, 2, "", false, false);
                port.number.mask = true;
            }
            s if s == SocketKey::C => {
                set_num(port, *c, -10_000.0, 10_000.0, 0.5, 2, "", false, false);
                port.number.mask = true;
            }
            _ => {}
        },
        NodeParams::VectorMath {
            a, b, c, scale, ..
        } => match socket {
            s if s == SocketKey::VECTOR_A => {
                port.default_value = GroupPortValue::Vec2([a[0], a[1]]);
                port.number.mask = true;
            }
            s if s == SocketKey::VECTOR_B => {
                port.default_value = GroupPortValue::Vec2([b[0], b[1]]);
                port.number.mask = true;
            }
            s if s == SocketKey::VECTOR_C => {
                port.default_value = GroupPortValue::Vec2([c[0], c[1]]);
                port.number.mask = true;
            }
            s if s == SocketKey::SCALE => {
                set_num(port, *scale, -10_000.0, 10_000.0, 0.1, 2, "", false, false);
                port.number.mask = true;
            }
            _ => {}
        },
        NodeParams::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
            ..
        } => {
            let val = match socket {
                s if s == SocketKey::VALUE => Some(*value),
                s if s == SocketKey::FROM_MIN => Some(*from_min),
                s if s == SocketKey::FROM_MAX => Some(*from_max),
                s if s == SocketKey::TO_MIN => Some(*to_min),
                s if s == SocketKey::TO_MAX => Some(*to_max),
                s if s == SocketKey::STEPS => Some(*steps),
                _ => None,
            };
            if let Some(v) = val {
                set_num(port, v, -10_000.0, 10_000.0, 0.05, 2, "", false, false);
                port.number.mask = true;
            }
        }
        NodeParams::Clamp {
            value, min, max, ..
        } => {
            let val = match socket {
                s if s == SocketKey::VALUE => Some(*value),
                s if s == SocketKey::MIN => Some(*min),
                s if s == SocketKey::MAX => Some(*max),
                _ => None,
            };
            if let Some(v) = val {
                set_num(port, v, -10_000.0, 10_000.0, 0.05, 2, "", false, false);
                port.number.mask = true;
            }
        }
        NodeParams::VectorXy { x, y, .. } => match socket {
            s if s == SocketKey::X => {
                set_num(port, *x, -10_000.0, 10_000.0, 1.0, 2, "", false, false)
            }
            s if s == SocketKey::Y => {
                set_num(port, *y, -10_000.0, 10_000.0, 1.0, 2, "", false, false)
            }
            _ => {}
        },
        NodeParams::Logic { a, b, .. } => match socket {
            s if s == SocketKey::A => port.default_value = GroupPortValue::Bool(*a),
            s if s == SocketKey::B => port.default_value = GroupPortValue::Bool(*b),
            _ => {}
        },
        NodeParams::Compare {
            data_type,
            epsilon,
            a_num,
            b_num,
            a_vec,
            b_vec,
            a_color,
            b_color,
            a_text,
            b_text,
            ..
        } => match socket {
            s if s == SocketKey::EPSILON => {
                set_num(port, *epsilon, 0.0, 10_000.0, 0.001, 4, "", false, false);
            }
            s if s == SocketKey::A => match data_type {
                crate::CompareDataType::Number => {
                    set_num(port, *a_num, -10_000.0, 10_000.0, 0.1, 2, "", false, false);
                }
                crate::CompareDataType::Vec2 => port.default_value = GroupPortValue::Vec2(*a_vec),
                crate::CompareDataType::Color => {
                    port.default_value = GroupPortValue::Color(*a_color);
                }
                crate::CompareDataType::Text => {
                    port.default_value = GroupPortValue::Text(a_text.clone());
                }
            },
            s if s == SocketKey::B => match data_type {
                crate::CompareDataType::Number => {
                    set_num(port, *b_num, -10_000.0, 10_000.0, 0.1, 2, "", false, false);
                }
                crate::CompareDataType::Vec2 => port.default_value = GroupPortValue::Vec2(*b_vec),
                crate::CompareDataType::Color => {
                    port.default_value = GroupPortValue::Color(*b_color);
                }
                crate::CompareDataType::Text => {
                    port.default_value = GroupPortValue::Text(b_text.clone());
                }
            },
            _ => {}
        },
        NodeParams::IfElse {
            data_type,
            condition,
            true_value,
            false_value,
        } => match socket {
            s if s == SocketKey::CONDITION => {
                port.default_value = GroupPortValue::Bool(*condition);
            }
            s if s == SocketKey::TRUE => {
                if *data_type == SocketType::Number
                    && let GroupPortValue::Number(v) = *true_value
                {
                    set_num(port, v, -10_000.0, 10_000.0, 0.1, 2, "", false, false);
                } else {
                    port.default_value = true_value.clone();
                }
            }
            s if s == SocketKey::FALSE => {
                if *data_type == SocketType::Number
                    && let GroupPortValue::Number(v) = *false_value
                {
                    set_num(port, v, -10_000.0, 10_000.0, 0.1, 2, "", false, false);
                } else {
                    port.default_value = false_value.clone();
                }
            }
            _ => {}
        },
        NodeParams::ToText {
            data_type,
            number,
            bool_val,
            vec2,
            color,
            decimals,
            ..
        } => match socket {
            s if s == SocketKey::VALUE => match data_type {
                crate::ToTextDataType::Number => {
                    set_num(port, *number, -10_000.0, 10_000.0, 0.1, 2, "", false, false);
                }
                crate::ToTextDataType::Bool => port.default_value = GroupPortValue::Bool(*bool_val),
                crate::ToTextDataType::Vec2 => port.default_value = GroupPortValue::Vec2(*vec2),
                crate::ToTextDataType::Color => port.default_value = GroupPortValue::Color(*color),
            },
            s if s == SocketKey::DECIMALS => {
                set_num(
                    port,
                    *decimals as f32,
                    -1.0,
                    crate::MAX_TEXT_DECIMALS as f32,
                    1.0,
                    0,
                    "",
                    false,
                    false,
                );
            }
            _ => {}
        },
        NodeParams::ParseText {
            target,
            text,
            fallback_num,
            fallback_bool,
            fallback_color,
        } => match socket {
            s if s == SocketKey::TEXT => port.default_value = GroupPortValue::Text(text.clone()),
            s if s == SocketKey::FALLBACK => match target {
                crate::ParseTextTarget::Number => {
                    set_num(
                        port,
                        *fallback_num,
                        -10_000.0,
                        10_000.0,
                        0.1,
                        2,
                        "",
                        false,
                        false,
                    );
                }
                crate::ParseTextTarget::Bool => {
                    port.default_value = GroupPortValue::Bool(*fallback_bool);
                }
                crate::ParseTextTarget::Color => {
                    port.default_value = GroupPortValue::Color(*fallback_color);
                }
            },
            _ => {}
        },
        NodeParams::JoinText { delimiter, .. } => {
            if socket == SocketKey::DELIMITER {
                port.default_value = GroupPortValue::Text(delimiter.clone());
            }
        }
        NodeParams::TextTemplate {
            template,
            slot_defaults,
            ..
        } => {
            if socket == SocketKey::TEMPLATE {
                port.default_value = GroupPortValue::Text(template.clone());
            } else if let Some(idx) = socket.template_slot_index() {
                port.default_value =
                    GroupPortValue::Text(slot_defaults.get(idx).cloned().unwrap_or_default());
            }
        }
        NodeParams::ReplaceText {
            text,
            find,
            replace,
            ..
        } => match socket {
            s if s == SocketKey::TEXT => port.default_value = GroupPortValue::Text(text.clone()),
            s if s == SocketKey::FIND => port.default_value = GroupPortValue::Text(find.clone()),
            s if s == SocketKey::REPLACE => {
                port.default_value = GroupPortValue::Text(replace.clone());
            }
            _ => {}
        },
        NodeParams::TextTransform { text, width, .. } => match socket {
            s if s == SocketKey::TEXT => port.default_value = GroupPortValue::Text(text.clone()),
            s if s == SocketKey::WIDTH => {
                set_num(
                    port,
                    *width as f32,
                    1.0,
                    crate::MAX_TEXT_WRAP_WIDTH as f32,
                    1.0,
                    0,
                    "",
                    false,
                    false,
                );
            }
            _ => {}
        },
        NodeParams::SliceSplitText {
            text,
            start,
            length,
            delimiter,
            index,
            pattern,
            ..
        } => match socket {
            s if s == SocketKey::TEXT => port.default_value = GroupPortValue::Text(text.clone()),
            s if s == SocketKey::START => {
                set_num(port, *start as f32, -10_000.0, 10_000.0, 1.0, 0, "", false, false);
            }
            s if s == SocketKey::LENGTH => {
                set_num(port, *length as f32, -1.0, 10_000.0, 1.0, 0, "", false, false);
            }
            s if s == SocketKey::DELIMITER => {
                port.default_value = GroupPortValue::Text(delimiter.clone());
            }
            s if s == SocketKey::INDEX => {
                set_num(port, *index as f32, -10_000.0, 10_000.0, 1.0, 0, "", false, false);
            }
            s if s == SocketKey::PATTERN => {
                port.default_value = GroupPortValue::Text(pattern.clone());
            }
            _ => {}
        },
        NodeParams::TextInfo { text } => {
            if socket == SocketKey::TEXT {
                port.default_value = GroupPortValue::Text(text.clone());
            }
        }
        NodeParams::TextMatch { text, pattern, .. } => match socket {
            s if s == SocketKey::TEXT => port.default_value = GroupPortValue::Text(text.clone()),
            s if s == SocketKey::PATTERN => {
                port.default_value = GroupPortValue::Text(pattern.clone());
            }
            _ => {}
        },
        NodeParams::TextToImage(params) => match socket {
            s if s == SocketKey::TEXT => {
                port.default_value = GroupPortValue::Text(params.text.clone());
            }
            s if s == SocketKey::COLOR => {
                port.default_value = GroupPortValue::Color(params.color);
            }
            s if s == SocketKey::BACKGROUND => {
                port.default_value = GroupPortValue::Color(params.bg_color);
            }
            s if s == SocketKey::SIZE => {
                set_num(
                    port,
                    params.font_size,
                    crate::MIN_TEXT_IMAGE_SIZE,
                    crate::MAX_TEXT_IMAGE_SIZE,
                    1.0,
                    1,
                    "px",
                    false,
                    false,
                );
            }
            s if s == SocketKey::WIDTH => {
                set_num(
                    port,
                    params.width as f32,
                    crate::MIN_TEXT_IMAGE_DIM as f32,
                    crate::MAX_TEXT_IMAGE_DIM as f32,
                    1.0,
                    0,
                    "px",
                    false,
                    false,
                );
            }
            _ => {}
        },
        NodeParams::FillStroke {
            fill_r,
            fill_g,
            fill_b,
            fill_a,
            stroke_r,
            stroke_g,
            stroke_b,
            stroke_a,
            stroke_width,
            ..
        } => match socket {
            s if s == SocketKey::FILL => {
                port.default_value = GroupPortValue::Color([*fill_r, *fill_g, *fill_b, *fill_a]);
            }
            s if s == SocketKey::STROKE => {
                port.default_value =
                    GroupPortValue::Color([*stroke_r, *stroke_g, *stroke_b, *stroke_a]);
            }
            s if s == SocketKey::WIDTH => {
                set_num(port, *stroke_width, 0.0, 255.0, 0.5, 1, "", false, false)
            }
            _ => {}
        },
        NodeParams::Blank {
            width,
            height,
            unit,
            ppi,
            background,
            ..
        } => match socket {
            s if s == SocketKey::WIDTH => {
                set_num(port, *width, 1.0, 16_384.0, 1.0, 0, "", false, false)
            }
            s if s == SocketKey::HEIGHT => {
                set_num(port, *height, 1.0, 16_384.0, 1.0, 0, "", false, false)
            }
            s if s == SocketKey::PPI => set_num(port, *ppi, 1.0, 2400.0, 1.0, 0, "", false, true),
            s if s == SocketKey::UNIT => {
                port.default_value = GroupPortValue::Text(unit.as_str().to_string());
            }
            s if s == SocketKey::BACKGROUND => {
                port.default_value = GroupPortValue::Text(background.as_str().to_string());
            }
            _ => {}
        },
        NodeParams::Noise(noise) => match socket {
            s if s == SocketKey::WIDTH => {
                set_num(port, noise.width as f32, 1.0, 16_384.0, 1.0, 0, "", false, true)
            }
            s if s == SocketKey::HEIGHT => {
                set_num(port, noise.height as f32, 1.0, 16_384.0, 1.0, 0, "", false, true)
            }
            s if s == SocketKey::SCALE => {
                set_num(port, noise.scale, 0.01, 1024.0, 0.1, 2, "", false, false)
            }
            s if s == SocketKey::SEED => {
                set_num(port, noise.seed as f32, 0.0, 1_000_000_000.0, 1.0, 0, "", false, true)
            }
            s if s == SocketKey::Z => {
                set_num(port, noise.z, -1_000_000.0, 1_000_000.0, 0.1, 2, "", false, false)
            }
            s if s == SocketKey::OCTAVES => {
                set_num(port, f32::from(noise.octaves), 1.0, 12.0, 1.0, 0, "", true, true)
            }
            s if s == SocketKey::PERSISTENCE => {
                set_num(port, noise.persistence, 0.0, 1.0, 0.05, 2, "", true, false)
            }
            s if s == SocketKey::LACUNARITY => {
                set_num(port, noise.lacunarity, 0.01, 8.0, 0.1, 2, "", false, false)
            }
            s if s == SocketKey::WARP_STRENGTH => {
                set_num(port, noise.warp_strength, -8.0, 8.0, 0.05, 2, "", true, false)
            }
            s if s == SocketKey::CONTRAST => {
                set_num(port, noise.contrast, 0.0, 4.0, 0.05, 2, "", true, false)
            }
            s if s == SocketKey::BRIGHTNESS => {
                set_num(port, noise.brightness, -1.0, 1.0, 0.05, 2, "", true, false)
            }
            _ => {}
        },
        _ => {}
    }
    port.sanitize_default_value();
}

impl GroupPort {
    fn binding_matches(&self, member_key: &str, socket: SocketKey, dir: SocketDir) -> bool {
        !self.member_key.is_empty()
            && self.member_key == member_key
            && self.socket == socket
            && self.dir == dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::node_payload::{MathOp, NodeKind, NodePayload};
    use crate::math::Transform2D;
    use crate::{load_duckx, save_duckx};

    fn node(doc: &mut Document, kind: NodeKind) -> ObjectId {
        doc.add_node(
            kind.default_title(),
            NodePayload::new(kind),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap()
    }

    #[test]
    fn pin_feeds_the_member_and_a_leaving_wire_publishes_the_output() {
        let mut doc = Document::new();
        let group = node(&mut doc, NodeKind::NodeGroup);
        let math = doc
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
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.set_parent(math, Some(group)).unwrap();
        let value = doc
            .add_node(
                "Value",
                NodePayload::from_params(NodeParams::Value { value: 10.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let params = doc
            .toggled_group_params(group, math, SocketKey::A)
            .expect("pin");
        let Payload::Node(mut group_node) = doc.object_payload(group).unwrap() else {
            panic!("group");
        };
        group_node.params = params;
        doc.replace_payload(group, Payload::Node(group_node));
        let port = doc
            .node_group_data(group)
            .unwrap()
            .ports
            .iter()
            .find(|port| port.dir == SocketDir::In)
            .unwrap()
            .key;
        doc.connect(value, SocketKey::VALUE, group, port).unwrap();
        assert_eq!(
            doc.eval_lightweight_output(math, SocketKey::RESULT),
            Some(crate::ScalarValue::Number(14.0))
        );

        let output = node(&mut doc, NodeKind::Output);
        doc.connect(math, SocketKey::RESULT, output, SocketKey::INPUT)
            .unwrap();
        let published = doc
            .node_group_data(group)
            .unwrap()
            .ports
            .iter()
            .find(|port| port.dir == SocketDir::Out)
            .expect("published output")
            .key;
        assert!(
            doc.connections_from(group)
                .iter()
                .any(|(_, conn)| conn.from_socket == published && conn.to_object == output)
        );
        assert_eq!(
            doc.eval_lightweight_output(output, SocketKey::INPUT),
            Some(crate::ScalarValue::Number(14.0))
        );
        assert!(!shown_on_canvas(&doc, math, None));
        assert!(shown_on_canvas(&doc, math, Some(group)));
        assert!(!shown_on_canvas(&doc, group, Some(group)));
        assert!(in_edit_scope(&doc, math, group));
        assert!(shown_on_canvas(&doc, output, Some(group)));
        assert!(!in_edit_scope(&doc, output, group));

        let selected = crate::select_in_scope(&doc, [math, output], None);
        assert_eq!(selected, vec![output]);
        let covering_the_card = crate::select_in_scope(&doc, [math, output, group], None);
        assert!(covering_the_card.contains(&group));
        assert!(covering_the_card.contains(&output));
        assert!(!covering_the_card.contains(&math));
    }

    #[test]
    fn empty_group_roundtrips() {
        let mut doc = Document::new();
        let group = node(&mut doc, NodeKind::NodeGroup);
        let bytes = save_duckx(&doc).unwrap();
        let loaded = load_duckx(&bytes).unwrap();
        let id = loaded
            .object_by_key(doc.object(group).unwrap().key())
            .unwrap();
        assert!(loaded.node_group_data(id).unwrap().ports.is_empty());
    }

    #[test]
    fn leaving_wire_undo_removes_the_port_and_the_group_can_be_entered() {
        use crate::{ConnectSockets, OpResult, Session};

        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let group = node(session.document_mut(), NodeKind::NodeGroup);
        let math = node(session.document_mut(), NodeKind::Math);
        session
            .document_mut()
            .set_parent(math, Some(group))
            .unwrap();
        let output = node(session.document_mut(), NodeKind::Output);
        assert!(session.enter_group(group));
        assert_eq!(session.isolated_group(), Some(group));
        let OpResult::Done(_) = session.exec(ConnectSockets {
            from_object: math,
            from_socket: SocketKey::RESULT,
            to_object: output,
            to_socket: SocketKey::INPUT,
        }) else {
            panic!("connect");
        };
        assert!(
            session
                .document()
                .node_group_data(group)
                .unwrap()
                .ports
                .iter()
                .any(|port| port.dir == SocketDir::Out)
        );
        assert!(session.undo());
        assert!(
            session
                .document()
                .node_group_data(group)
                .unwrap()
                .ports
                .is_empty()
        );
        assert!(session.document().connections_from(math).is_empty());
        assert!(session.document().connections_from(group).is_empty());
    }

    #[test]
    fn custom_ports_v2_roundtrip_reorder_and_type_change_prunes_wires() {
        use crate::{
            AddObject, ConnectSockets, GroupPortNumberConfig, GroupPortValue, NewObject,
            OpResult, Session, SetNode,
        };

        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let OpResult::Done(group) = session.exec(AddObject {
            name: "My Group".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::NodeGroup)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add group");
        };
        let OpResult::Done(val_node) = session.exec(AddObject {
            name: "Val".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Value)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add value");
        };

        let mut data = session.document().node_group_data(group).unwrap();
        let k_num = data
            .add_custom_port(SocketDir::In, SocketType::Number, "Opacity")
            .unwrap();
        {
            let p = data.port_mut(k_num).unwrap();
            p.description = "Opacity factor".into();
            p.default_value = GroupPortValue::Number(0.65);
            p.number = GroupPortNumberConfig {
                min: 0.0,
                max: 1.0,
                step: 0.05,
                precision: 2,
                unit: "%".into(),
                slider: true,
                integer: false,
                mask: true,
            };
        }
        let k_bool = data
            .add_custom_port(SocketDir::In, SocketType::Bool, "Enabled")
            .unwrap();
        data.port_mut(k_bool).unwrap().default_value = GroupPortValue::Bool(true);
        let k_text = data
            .add_custom_port(SocketDir::In, SocketType::Text, "Tag")
            .unwrap();
        data.port_mut(k_text).unwrap().default_value = GroupPortValue::Text("hero".into());
        let k_color = data
            .add_custom_port(SocketDir::In, SocketType::Color, "Tint")
            .unwrap();
        data.port_mut(k_color).unwrap().default_value =
            GroupPortValue::Color([0.2, 0.4, 0.8, 1.0]);
        let k_vec = data
            .add_custom_port(SocketDir::In, SocketType::Vec2, "Offset")
            .unwrap();
        data.port_mut(k_vec).unwrap().default_value = GroupPortValue::Vec2([12.0, -4.0]);
        let _k_img = data
            .add_custom_port(SocketDir::In, SocketType::Image, "Layer")
            .unwrap();
        let _k_path = data
            .add_custom_port(SocketDir::In, SocketType::Path, "Clip")
            .unwrap();
        let _k_obj = data
            .add_custom_port(SocketDir::In, SocketType::Object, "Source")
            .unwrap();
        let k_out = data
            .add_custom_port(SocketDir::Out, SocketType::Number, "Score")
            .unwrap();

        let OpResult::Done(_) = session.exec(SetNode {
            id: group,
            node: NodePayload::from_params(NodeParams::NodeGroup(data), false),
            coalesce: false,
        }) else {
            panic!("set custom ports");
        };

        // Installed interface nodes live inside the group and expose every port.
        let (ins, outs) = session.document().group_interface_nodes(group);
        assert_eq!(ins.len(), 1);
        assert_eq!(outs.len(), 1);
        assert!(
            session
                .document()
                .object_sockets(group)
                .iter()
                .any(|s| s.key == k_num && s.mask)
        );
        assert!(
            session
                .document()
                .object_sockets(outs[0])
                .iter()
                .any(|s| s.key == k_out && s.dir == SocketDir::In)
        );

        // Save/load v2 preserves custom port types, defaults, descriptions, and numeric config.
        let saved = save_duckx(session.document()).unwrap();
        let loaded = load_duckx(&saved).unwrap();
        let loaded_group = loaded
            .object_by_key(session.document().object(group).unwrap().key())
            .unwrap();
        let loaded_data = loaded.node_group_data(loaded_group).unwrap();
        assert_eq!(loaded_data.ports.len(), 9);
        let lp_num = loaded_data.port(k_num).unwrap();
        assert_eq!(lp_num.display_label(), "Opacity");
        assert_eq!(lp_num.description, "Opacity factor");
        assert_eq!(lp_num.default_value, GroupPortValue::Number(0.65));
        assert!(lp_num.number.slider);
        assert!(lp_num.number.mask);
        assert_eq!(lp_num.number.unit, "%");
        assert_eq!(
            loaded_data.port(k_vec).unwrap().default_value,
            GroupPortValue::Vec2([12.0, -4.0])
        );

        // Wire Value -> k_num, reorder ports, then change k_num type to Image -> wire pruned.
        let OpResult::Done(_) = session.exec(ConnectSockets {
            from_object: val_node,
            from_socket: SocketKey::VALUE,
            to_object: group,
            to_socket: k_num,
        }) else {
            panic!("wire val -> group");
        };
        assert!(
            session
                .document()
                .connection_to_input(group, k_num)
                .is_some()
        );

        let mut edited = session.document().node_group_data(group).unwrap();
        assert!(edited.move_port(k_bool, -1));
        assert_eq!(edited.ports[0].key, k_bool);
        let p_num = edited.port_mut(k_num).unwrap();
        p_num.ty = SocketType::Image;
        p_num.default_value = GroupPortValue::default_for(SocketType::Image);
        p_num.number.mask = false;
        let OpResult::Done(_) = session.exec(SetNode {
            id: group,
            node: NodePayload::from_params(NodeParams::NodeGroup(edited), false),
            coalesce: false,
        }) else {
            panic!("change port type");
        };
        assert!(
            session
                .document()
                .connection_to_input(group, k_num)
                .is_none(),
            "type-incompatible external wire must be pruned when port type changes"
        );
    }

    #[test]
    fn canvas_text_preserves_formatting_and_color_through_node_group() {
        let mut doc = Document::new();
        let mut styled = crate::Text::new("Duckx Title");
        styled.font_size = 42.0;
        styled.letter_spacing = 3.5;
        styled.color = crate::Rgba::new(0.9, 0.25, 0.15, 1.0);
        let text_id = doc
            .add_text("Styled", styled.clone(), Transform2D::IDENTITY, None)
            .unwrap();

        let group = node(&mut doc, NodeKind::NodeGroup);
        let outline = node(&mut doc, NodeKind::CreateOutline);
        doc.set_parent(outline, Some(group)).unwrap();
        let p_text = doc.toggled_group_params(group, outline, SocketKey::TEXT).unwrap();
        let k_text = match &p_text {
            NodeParams::NodeGroup(d) => d.ports[0].key,
            _ => panic!(),
        };
        let Payload::Node(mut gn) = doc.object_payload(group).unwrap() else {
            panic!();
        };
        gn.params = p_text;
        doc.replace_payload(group, Payload::Node(gn));
        let gin = node(&mut doc, NodeKind::GroupInput);
        doc.set_parent(gin, Some(group)).unwrap();
        doc.connect(gin, k_text, outline, SocketKey::TEXT).unwrap();
        doc.connect(text_id, SocketKey::TEXT, group, k_text).unwrap();

        let (resolved_id, resolved_text) = doc
            .connected_text_source(outline)
            .expect("connected text source inside group");
        assert_eq!(resolved_id, text_id);
        assert_eq!(resolved_text.content, styled.content);
        assert_eq!(resolved_text.font_size, styled.font_size);
        assert_eq!(resolved_text.letter_spacing, styled.letter_spacing);
        assert_eq!(resolved_text.color, styled.color);

        // Also route Text.color through a Color Group Input port.
        let mut gdata = doc.node_group_data(group).unwrap();
        let k_col = gdata
            .add_custom_port(SocketDir::In, SocketType::Color, "TextColor")
            .unwrap();
        let Payload::Node(mut gn2) = doc.object_payload(group).unwrap() else {
            panic!();
        };
        gn2.params = NodeParams::NodeGroup(gdata);
        doc.replace_payload(group, Payload::Node(gn2));
        doc.connect(text_id, SocketKey::COLOR, group, k_col).unwrap();

        assert_eq!(doc.eval_color_output(gin, k_col), Some(styled.color));
    }

    #[test]
    fn canvas_draw_line_comic_code_markdown_bookmark_eval_through_group() {
        let mut doc = Document::new();
        let (draw, _) = crate::Draw::from_stroke(crate::DrawStroke {
            color: crate::Rgba::BLACK,
            width: 2.0,
            dashed: false,
            dash_length: 4.0,
            dash_gap: 4.0,
            points: vec![
                crate::math::Vec2::new(0.0, 0.0),
                crate::math::Vec2::new(318.0, 178.0),
            ],
        })
        .unwrap();
        let draw_w = draw.size.x;
        let draw_h = draw.size.y;
        let draw_id = doc
            .add_draw("Draw", draw, Transform2D::IDENTITY, None)
            .unwrap();
        let (line, _) = crate::Line::from_endpoints(
            crate::math::Vec2::ZERO,
            crate::math::Vec2::new(120.0, 50.0),
            crate::Rgba::BLACK,
            2.0,
        );
        let line_id = doc
            .add_line("Line", line, Transform2D::IDENTITY, None)
            .unwrap();
        let mut comic = crate::ComicGrid::default();
        comic.width = 500.0;
        comic.height = 700.0;
        let comic_id = doc
            .add_comic_grid("Comic", comic, Transform2D::IDENTITY, None)
            .unwrap();
        let code = crate::CodeBlock::new("fn main() {}", "rust", "main.rs");
        let code_id = doc
            .add_code_block("Code", code, Transform2D::IDENTITY, None)
            .unwrap();
        let md = crate::Markdown::new("# Heading", "README.md");
        let md_id = doc
            .add_markdown("MD", md, Transform2D::IDENTITY, None)
            .unwrap();
        let bm = crate::Bookmark::new(
            "https://duckx.dev",
            crate::Rgba::new(1.0, 1.0, 1.0, 1.0),
            crate::Rgba::BLACK,
        );
        let bm_id = doc
            .add_bookmark("BM", bm, Transform2D::IDENTITY, None)
            .unwrap();

        // Build a pass-through NodeGroup for every socket under test.
        let group = node(&mut doc, NodeKind::NodeGroup);
        let gin = node(&mut doc, NodeKind::GroupInput);
        let gout = node(&mut doc, NodeKind::GroupOutput);
        doc.set_parent(gin, Some(group)).unwrap();
        doc.set_parent(gout, Some(group)).unwrap();

        let mut gdata = NodeGroupData::default();
        let p_in_w = gdata
            .add_custom_port(SocketDir::In, SocketType::Number, "W")
            .unwrap();
        let p_out_w = gdata
            .add_custom_port(SocketDir::Out, SocketType::Number, "WOut")
            .unwrap();
        let p_in_t = gdata
            .add_custom_port(SocketDir::In, SocketType::Text, "T")
            .unwrap();
        let p_out_t = gdata
            .add_custom_port(SocketDir::Out, SocketType::Text, "TOut")
            .unwrap();
        let Payload::Node(mut gn) = doc.object_payload(group).unwrap() else {
            panic!();
        };
        gn.params = NodeParams::NodeGroup(gdata);
        doc.replace_payload(group, Payload::Node(gn));
        doc.connect(gin, p_in_w, gout, p_out_w).unwrap();
        doc.connect(gin, p_in_t, gout, p_out_t).unwrap();

        for (src, sock, expected) in [
            (draw_id, SocketKey::WIDTH, draw_w),
            (draw_id, SocketKey::HEIGHT, draw_h),
            (line_id, SocketKey::WIDTH, 120.0),
            (line_id, SocketKey::HEIGHT, 50.0),
            (comic_id, SocketKey::WIDTH, 500.0),
            (comic_id, SocketKey::HEIGHT, 700.0),
        ] {
            if let Some((cid, _)) = doc.connection_to_input(group, p_in_w) {
                doc.disconnect(cid);
            }
            doc.connect(src, sock, group, p_in_w).unwrap();
            assert_eq!(
                doc.eval_lightweight_output(group, p_out_w),
                doc.eval_lightweight_output(src, sock)
            );
            assert_eq!(
                doc.eval_lightweight_output(group, p_out_w),
                Some(crate::ScalarValue::Number(expected))
            );
        }

        for (src, expected) in [
            (code_id, "fn main() {}"),
            (md_id, "# Heading"),
            (bm_id, "https://duckx.dev"),
        ] {
            if let Some((cid, _)) = doc.connection_to_input(group, p_in_t) {
                doc.disconnect(cid);
            }
            doc.connect(src, SocketKey::TEXT, group, p_in_t).unwrap();
            assert_eq!(
                doc.eval_lightweight_output(group, p_out_t),
                doc.eval_lightweight_output(src, SocketKey::TEXT)
            );
            assert_eq!(
                doc.eval_lightweight_output(group, p_out_t),
                Some(crate::ScalarValue::Text(expected.into()))
            );
        }
    }

    #[test]
    fn unwired_group_port_defaults_feed_inner_nodes_and_external_wire_overrides() {
        let mut doc = Document::new();
        let group = node(&mut doc, NodeKind::NodeGroup);
        let gin = node(&mut doc, NodeKind::GroupInput);
        let gout = node(&mut doc, NodeKind::GroupOutput);
        let math = node(&mut doc, NodeKind::Math);
        doc.set_parent(gin, Some(group)).unwrap();
        doc.set_parent(gout, Some(group)).unwrap();
        doc.set_parent(math, Some(group)).unwrap();

        let mut gdata = NodeGroupData::default();
        let p_in = gdata
            .add_custom_port(SocketDir::In, SocketType::Number, "A")
            .unwrap();
        gdata.port_mut(p_in).unwrap().default_value = GroupPortValue::Number(9.0);
        let p_out = gdata
            .add_custom_port(SocketDir::Out, SocketType::Number, "Sum")
            .unwrap();
        let Payload::Node(mut gn) = doc.object_payload(group).unwrap() else {
            panic!();
        };
        gn.params = NodeParams::NodeGroup(gdata);
        doc.replace_payload(group, Payload::Node(gn));

        doc.connect(gin, p_in, math, SocketKey::A).unwrap();
        doc.connect(math, SocketKey::RESULT, gout, p_out).unwrap();
        // Default Math is Add(a=0, b=0); unwired group default 9 + 0 = 9.
        assert_eq!(
            doc.eval_lightweight_output(group, p_out),
            Some(crate::ScalarValue::Number(9.0))
        );

        let ext = doc
            .add_node(
                "V",
                NodePayload::from_params(NodeParams::Value { value: 25.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(ext, SocketKey::VALUE, group, p_in).unwrap();
        assert_eq!(
            doc.eval_lightweight_output(group, p_out),
            Some(crate::ScalarValue::Number(25.0))
        );
    }

    #[test]
    fn group_fanout_nested_ungroup_duplicate_and_rename() {
        use crate::{
            AddObject, ConnectSockets, DuplicateNodeWithWires, DuplicateObjects, NewObject,
            OpResult, RenameObject, Session, UngroupObjects,
        };

        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let OpResult::Done(src_val) = session.exec(AddObject {
            name: "Src".into(),
            object: NewObject::Node(NodePayload::from_params(
                NodeParams::Value { value: 5.0 },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        let OpResult::Done(group) = session.exec(AddObject {
            name: "Nested".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::NodeGroup)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        let OpResult::Done(m1) = session.exec(AddObject {
            name: "M1".into(),
            object: NewObject::Node(NodePayload::from_params(
                NodeParams::Math {
                    op: crate::MathOp::Add,
                    a: 0.0,
                    b: 1.0,
                    c: 0.0,
                    clamp: false,
                },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: Some(group),
        }) else {
            panic!();
        };
        let OpResult::Done(m2) = session.exec(AddObject {
            name: "M2".into(),
            object: NewObject::Node(NodePayload::from_params(
                NodeParams::Math {
                    op: crate::MathOp::Add,
                    a: 0.0,
                    b: 2.0,
                    c: 0.0,
                    clamp: false,
                },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: Some(group),
        }) else {
            panic!();
        };
        let OpResult::Done(out1) = session.exec(AddObject {
            name: "Out1".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Output)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        let OpResult::Done(out2) = session.exec(AddObject {
            name: "Out2".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Output)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };

        // Create GroupInput/GroupOutput with custom sockets fanning out `in_x` to BOTH m1 & m2.
        let mut gdata = NodeGroupData::default();
        let in_x = gdata
            .add_custom_port(SocketDir::In, SocketType::Number, "X")
            .unwrap();
        let o1 = gdata
            .add_custom_port(SocketDir::Out, SocketType::Number, "O1")
            .unwrap();
        let o2 = gdata
            .add_custom_port(SocketDir::Out, SocketType::Number, "O2")
            .unwrap();
        session.exec(crate::SetNode {
            id: group,
            node: NodePayload::from_params(NodeParams::NodeGroup(gdata), false),
            coalesce: false,
        });
        let (ins, outs) = session.document().group_interface_nodes(group);
        let (gin, gout) = (ins[0], outs[0]);
        for (a, sa, b, sb) in [
            (src_val, SocketKey::VALUE, group, in_x),
            (gin, in_x, m1, SocketKey::A),
            (gin, in_x, m2, SocketKey::A),
            (m1, SocketKey::RESULT, gout, o1),
            (m2, SocketKey::RESULT, gout, o2),
            (group, o1, out1, SocketKey::INPUT),
            (group, o2, out2, SocketKey::INPUT),
        ] {
            let OpResult::Done(_) = session.exec(ConnectSockets {
                from_object: a,
                from_socket: sa,
                to_object: b,
                to_socket: sb,
            }) else {
                panic!("connect {sa:?}->{sb:?}");
            };
        }
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(out1, SocketKey::INPUT),
            Some(crate::ScalarValue::Number(6.0))
        );
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(out2, SocketKey::INPUT),
            Some(crate::ScalarValue::Number(7.0))
        );

        // Rename group via RenameObject + verify undo/redo.
        let OpResult::Done(_) = session.exec(RenameObject {
            id: group,
            name: "Custom Math Pair".into(),
        }) else {
            panic!();
        };
        assert_eq!(session.document().object(group).unwrap().name(), "Custom Math Pair");
        assert!(session.undo());
        assert_eq!(session.document().object(group).unwrap().name(), "Nested");
        assert!(session.redo());
        assert_eq!(session.document().object(group).unwrap().name(), "Custom Math Pair");

        // DuplicateObjects on the NodeGroup clones children & internal interface wires.
        session.select_only(group);
        let OpResult::Done(dups) = session.exec(DuplicateObjects) else {
            panic!();
        };
        let dup_group = dups[0];
        let dup_children = session.document().children(dup_group);
        assert_eq!(dup_children.len(), 4);
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(dup_group, o1),
            Some(crate::ScalarValue::Number(1.0)),
            "duplicated group should keep internal m1 -> gout wire (default 0 + 1)"
        );

        // DuplicateNodeWithWires clones group + preserves external input feed src_val -> dup_group2.
        let OpResult::Done(dup2) = session.exec(DuplicateNodeWithWires {
            source: group,
            translation: crate::math::Vec2::new(100.0, 0.0),
        }) else {
            panic!();
        };
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(dup2, o2),
            Some(crate::ScalarValue::Number(7.0))
        );

        // UngroupObjects preserves all fan-out and output connections cleanly.
        let OpResult::Done(_) = session.exec(UngroupObjects { id: group }) else {
            panic!();
        };
        assert!(session.document().object(group).is_none());
        assert!(session.document().object(gin).is_none());
        assert!(session.document().object(gout).is_none());
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(out1, SocketKey::INPUT),
            Some(crate::ScalarValue::Number(6.0))
        );
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(out2, SocketKey::INPUT),
            Some(crate::ScalarValue::Number(7.0))
        );
    }
}
