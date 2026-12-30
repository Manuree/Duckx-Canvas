//! Node connections, socket queries, subgraph traversal, and lightweight scalar evaluation.
//!
//! A [`Connection`] carries data. It is not a visual [`crate::LinkId`].
//! Heavy image pipelines are pulled from Output sinks via `duckx-render::NodeEvalEngine`.
//! Fast scalar nodes (`Value`, `Math`, object metadata sockets) evaluate synchronously here.

use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};

use crate::data::document::{Document, DocumentError};
use crate::data::math_nodes::{eval_clamp, eval_map_range};
use crate::data::node_payload::{
    BlankBackground, BlankUnit, ChannelMode, ImageInputSource, MAX_BLEND_LAYERS,
    MAX_CUSTOM_CHANNELS, NodeKind, NodeParams, ResizeFit, VectorXyMode, tile_count_from_number,
    tile_output_size,
};
use crate::data::noise::NoiseParams;
use crate::data::nodes::{
    Connection, HandleTag, SocketDef, SocketDir, SocketKey, find_socket, handle_tags_compatible,
    input_accepts, node_socket_defs, socket_defs, socket_defs_compatible,
};
use crate::data::payload::Payload;
use crate::{AssetId, ConnectionId, ObjectId};

/// Sockets on a fresh node that can take over one existing wire.
///
/// `input` receives the wire's source. `output` feeds the wire's target.
/// A side is `None` when the node has no socket of that type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WireSplice {
    pub input: Option<SocketKey>,
    pub output: Option<SocketKey>,
}

impl WireSplice {
    pub fn connects(&self) -> bool {
        self.input.is_some() || self.output.is_some()
    }
}

/// Result of evaluating a lightweight scalar/text socket synchronously.
#[derive(Clone, Debug, PartialEq)]
pub enum ScalarValue {
    Number(f32),
    Text(String),
    Bool(bool),
    Vec2(f32, f32),
}

impl ScalarValue {
    pub fn as_number(&self) -> Option<f32> {
        match self {
            Self::Number(v) => Some(*v),
            Self::Text(s) => s.trim().parse::<f32>().ok().filter(|v| v.is_finite()),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Self::Vec2(x, _) => Some(*x),
        }
    }

    pub fn as_vec2(&self) -> Option<(f32, f32)> {
        match self {
            Self::Vec2(x, y) if x.is_finite() && y.is_finite() => Some((*x, *y)),
            _ => None,
        }
    }

    pub fn format_compact(&self) -> String {
        match self {
            Self::Number(v) => {
                if !v.is_finite() {
                    "0".to_string()
                } else if (v - v.round()).abs() < 1e-4 {
                    format!("{}", v.round() as i64)
                } else {
                    let s = format!("{v:.3}");
                    s.trim_end_matches('0').trim_end_matches('.').to_string()
                }
            }
            Self::Text(s) => s.clone(),
            Self::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            Self::Vec2(x, y) => format!(
                "{}, {}",
                Self::Number(*x).format_compact(),
                Self::Number(*y).format_compact()
            ),
        }
    }
}

fn parse_blank_unit(text: &str) -> Option<BlankUnit> {
    let name = text.trim().to_ascii_lowercase();
    BlankUnit::parse(&name).or(match name.as_str() {
        "pixel" | "pixels" => Some(BlankUnit::Pixels),
        "inch" | "inches" => Some(BlankUnit::Inches),
        "centimeter" | "centimeters" => Some(BlankUnit::Centimeters),
        _ => None,
    })
}

fn parse_blank_background(text: &str) -> Option<BlankBackground> {
    BlankBackground::parse(text.trim().to_ascii_lowercase().as_str())
}

const MAX_PIXEL_DIM: u32 = 16_384;

fn inline_port_value_to_scalar(
    data_type: crate::SocketType,
    value: &crate::GroupPortValue,
) -> Option<ScalarValue> {
    match (data_type, value) {
        (crate::SocketType::Number, crate::GroupPortValue::Number(v)) => {
            Some(ScalarValue::Number(*v))
        }
        (crate::SocketType::Number, _) => Some(ScalarValue::Number(0.0)),
        (crate::SocketType::Bool, crate::GroupPortValue::Bool(b)) => Some(ScalarValue::Bool(*b)),
        (crate::SocketType::Bool, _) => Some(ScalarValue::Bool(false)),
        (crate::SocketType::Text, crate::GroupPortValue::Text(s)) => {
            Some(ScalarValue::Text(s.clone()))
        }
        (crate::SocketType::Text, _) => Some(ScalarValue::Text(String::new())),
        (crate::SocketType::Vec2, crate::GroupPortValue::Vec2([x, y])) => {
            Some(ScalarValue::Vec2(*x, *y))
        }
        (crate::SocketType::Vec2, _) => Some(ScalarValue::Vec2(0.0, 0.0)),
        _ => None,
    }
}

fn clamp_pixel_dim(value: f32) -> u32 {
    if !value.is_finite() {
        return 1;
    }
    value.round().clamp(1.0, MAX_PIXEL_DIM as f32) as u32
}

fn full_transform_canvas_size(
    src_w: u32,
    src_h: u32,
    x: f32,
    y: f32,
    rotation: f32,
    scale: f32,
) -> (u32, u32) {
    let src_w = src_w.max(1);
    let src_h = src_h.max(1);
    let scale = if scale.is_finite() && scale.abs() > 1e-4 {
        scale
    } else {
        1.0
    };
    let cx = src_w as f32 * 0.5;
    let cy = src_h as f32 * 0.5;
    let (s, c) = rotation.to_radians().sin_cos();
    let mut max_x = src_w as f32;
    let mut max_y = src_h as f32;
    let corners = [
        (0.0, 0.0),
        (src_w as f32, 0.0),
        (0.0, src_h as f32),
        (src_w as f32, src_h as f32),
    ];
    for (px, py) in corners {
        let dx = (px - cx) * scale;
        let dy = (py - cy) * scale;
        let mx = (dx * c - dy * s) + cx + x;
        let my = (dx * s + dy * c) + cy + y;
        if mx.is_finite() {
            max_x = max_x.max(mx);
        }
        if my.is_finite() {
            max_y = max_y.max(my);
        }
    }
    let extent = |val: f32| -> u32 {
        if !val.is_finite() {
            return 1;
        }
        let rounded = val.ceil().max(1.0);
        if rounded >= MAX_PIXEL_DIM as f32 {
            MAX_PIXEL_DIM
        } else {
            rounded as u32
        }
    };
    (extent(max_x), extent(max_y))
}

/// First socket in `dir` that `accepts` returns true for.
/// A socket named `prefer_first` wins, then `prefer_second`.
fn pick_splice_socket(
    defs: &[SocketDef],
    dir: SocketDir,
    mut accepts: impl FnMut(&SocketDef) -> bool,
    prefer_first: SocketKey,
    prefer_second: SocketKey,
) -> Option<SocketKey> {
    let mut first = None;
    let mut second = None;
    for def in defs {
        if def.dir != dir || !accepts(def) {
            continue;
        }
        if def.key == prefer_first {
            return Some(def.key);
        }
        if first.is_none() {
            first = Some(def.key);
        }
        if def.key == prefer_second {
            second = Some(def.key);
        }
    }
    second.or(first)
}

/// Socket definitions ordered for wire splicing.
///
/// `BlendingEffect` ("Layers") keeps top-to-bottom visual order in
/// [`node_socket_defs`], so reverse its `(image, opacity)` input pairs here
/// to prefer the base layer (`Layer 1` / `image_a`) first.
fn splice_socket_defs(params: &NodeParams) -> Cow<'static, [SocketDef]> {
    let defs = node_socket_defs(params);
    if let NodeParams::BlendingEffect { layers } = params {
        let count = layers.len().clamp(1, MAX_BLEND_LAYERS);
        let mut owned = defs.into_owned();
        let input_end = (count * 2).min(owned.len());
        owned[..input_end].as_chunks_mut::<2>().0.reverse();
        return Cow::Owned(owned);
    }
    defs
}

impl Document {
    pub fn connection(&self, id: ConnectionId) -> Option<Connection> {
        self.connections.get(id).copied()
    }

    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    pub fn iter_connections(&self) -> impl Iterator<Item = (ConnectionId, Connection)> + '_ {
        self.connections
            .iter()
            .map(|(id, connection)| (id, *connection))
    }

    /// True when an input socket has at least one connection.
    pub fn is_driven(&self, id: ObjectId, socket: SocketKey) -> bool {
        self.connections
            .iter()
            .any(|(_, connection)| connection.to_object == id && connection.to_socket == socket)
    }

    /// True when an output socket has at least one outgoing connection.
    pub fn has_outgoing_connection(&self, id: ObjectId, socket: SocketKey) -> bool {
        self.connections
            .iter()
            .any(|(_, connection)| connection.from_object == id && connection.from_socket == socket)
    }

    /// True when `id` is a [`NodeKind::Reroute`] hub node.
    pub fn is_reroute(&self, id: ObjectId) -> bool {
        matches!(
            self.object_payload(id),
            Some(Payload::Node(node)) if matches!(node.params, NodeParams::Reroute)
        )
    }

    fn reroute_upstream_type(&self, id: ObjectId) -> Option<(crate::SocketType, Option<HandleTag>)> {
        let mut curr = id;
        let mut visited = HashSet::new();
        for _ in 0..64 {
            if !visited.insert(curr) {
                return None;
            }
            let (_, conn) = self.connection_to_input(curr, SocketKey::INPUT)?;
            if self.is_reroute(conn.from_object) {
                curr = conn.from_object;
                continue;
            }
            let def = self.get_socket(conn.from_object, conn.from_socket, SocketDir::Out)?;
            return (def.ty != crate::SocketType::Any).then_some((def.ty, def.handle_tag));
        }
        None
    }

    fn reroute_downstream_targets(&self, id: ObjectId) -> Vec<SocketDef> {
        let mut targets = Vec::new();
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        queue.push_back(id);
        while let Some(curr) = queue.pop_front() {
            if !visited.insert(curr) {
                continue;
            }
            for (_, conn) in self.connections_from(curr) {
                if conn.from_socket != SocketKey::OUTPUT {
                    continue;
                }
                if self.is_reroute(conn.to_object) {
                    queue.push_back(conn.to_object);
                    continue;
                }
                if let Some(def) = self.get_socket(conn.to_object, conn.to_socket, SocketDir::In)
                    && def.ty != crate::SocketType::Any
                {
                    targets.push(def);
                }
            }
        }
        targets
    }

    fn reroute_infer_downstream_type(
        &self,
        id: ObjectId,
    ) -> (crate::SocketType, bool, Option<HandleTag>) {
        let targets = self.reroute_downstream_targets(id);
        if targets.is_empty() {
            return (crate::SocketType::Any, false, None);
        }
        if targets.iter().any(|d| d.ty == crate::SocketType::Image) {
            return (crate::SocketType::Image, false, None);
        }
        let ty = targets[0].ty;
        let mask = matches!(ty, crate::SocketType::Number | crate::SocketType::Vec2)
            && targets.iter().all(|d| d.mask);
        let handle_tag = if ty == crate::SocketType::Handle {
            targets.iter().find_map(|d| d.handle_tag)
        } else {
            None
        };
        (ty, mask, handle_tag)
    }

    fn reroute_resolved_sockets(&self, id: ObjectId) -> [SocketDef; 2] {
        let (ty, mask, handle_tag) = match self.reroute_upstream_type(id) {
            Some((t, tag)) => (t, false, tag),
            None => self.reroute_infer_downstream_type(id),
        };
        [
            SocketDef {
                key: SocketKey::INPUT,
                ty,
                dir: SocketDir::In,
                multi: false,
                mask,
                handle_tag,
            },
            SocketDef {
                key: SocketKey::OUTPUT,
                ty,
                dir: SocketDir::Out,
                multi: false,
                mask: false,
                handle_tag,
            },
        ]
    }

    /// Checks whether linking `(from_object, from_socket) -> (to_object, to_socket)` is type-valid,
    /// propagating constraints across any connected [`NodeKind::Reroute`] chains.
    pub(crate) fn sockets_compatible_for_link(
        &self,
        from_object: ObjectId,
        from_socket: SocketKey,
        to_object: ObjectId,
        to_socket: SocketKey,
    ) -> bool {
        let Some(from_def) = self.get_socket(from_object, from_socket, SocketDir::Out) else {
            return false;
        };
        let Some(to_def) = self.get_socket(to_object, to_socket, SocketDir::In) else {
            return false;
        };
        let from_is_reroute = self.is_reroute(from_object);
        let to_is_reroute = self.is_reroute(to_object);
        if !from_is_reroute && !to_is_reroute {
            return socket_defs_compatible(&from_def, &to_def);
        }
        let src_spec = if from_is_reroute {
            self.reroute_upstream_type(from_object)
        } else {
            (from_def.ty != crate::SocketType::Any).then_some((from_def.ty, from_def.handle_tag))
        };
        let mut targets = Vec::new();
        if to_is_reroute {
            targets.extend(self.reroute_downstream_targets(to_object));
        } else if to_def.ty != crate::SocketType::Any {
            targets.push(to_def);
        }
        if from_is_reroute && src_spec.is_none() {
            targets.extend(self.reroute_downstream_targets(from_object));
        }
        if targets.is_empty() {
            return true;
        }
        if let Some((concrete, src_tag)) = src_spec {
            let synthetic_from = SocketDef {
                key: from_def.key,
                ty: concrete,
                dir: SocketDir::Out,
                multi: false,
                mask: false,
                handle_tag: src_tag,
            };
            targets
                .iter()
                .all(|d| socket_defs_compatible(&synthetic_from, d))
        } else if targets.iter().all(|d| d.ty == crate::SocketType::Handle) {
            let first_tag = targets.iter().find_map(|d| d.handle_tag);
            targets
                .iter()
                .all(|d| handle_tags_compatible(first_tag, d.handle_tag))
        } else {
            crate::SocketType::ALL_USER_TYPES
                .iter()
                .any(|&t| targets.iter().all(|d| input_accepts(t, d)))
        }
    }

    /// Returns the socket schema for `id`, or an empty slice if missing.
    pub fn object_sockets(&self, id: ObjectId) -> Cow<'static, [SocketDef]> {
        if self.is_reroute(id) {
            return Cow::Owned(self.reroute_resolved_sockets(id).to_vec());
        }
        if let Some(defs) = self.interface_sockets(id) {
            return Cow::Owned(defs);
        }
        let Some(payload) = self.object_payload(id) else {
            return Cow::Borrowed(&[]);
        };
        socket_defs(&payload)
    }

    /// Looks up one socket definition on `id` by key and direction (`get_socket()`).
    pub fn get_socket(&self, id: ObjectId, key: SocketKey, dir: SocketDir) -> Option<SocketDef> {
        if self.is_reroute(id) {
            return self
                .reroute_resolved_sockets(id)
                .into_iter()
                .find(|def| def.key == key && def.dir == dir);
        }
        if let Some(defs) = self.interface_sockets(id) {
            return defs
                .into_iter()
                .find(|def| def.key == key && def.dir == dir);
        }
        let payload = self.object_payload(id)?;
        find_socket(&payload, key, dir)
    }

    /// Returns all output sockets declared by `id`.
    pub fn object_outputs(&self, id: ObjectId) -> Vec<SocketDef> {
        self.object_sockets(id)
            .iter()
            .copied()
            .filter(|def| def.dir == SocketDir::Out)
            .collect()
    }

    /// Returns all input sockets on `to_object` compatible with `(from_object, from_socket)`
    /// without introducing a cycle.
    pub fn compatible_inputs(
        &self,
        from_object: ObjectId,
        from_socket: SocketKey,
        to_object: ObjectId,
    ) -> Vec<SocketDef> {
        if from_object == to_object {
            return Vec::new();
        }
        if self.get_socket(from_object, from_socket, SocketDir::Out).is_none() {
            return Vec::new();
        }
        if self.reaches(to_object, from_object) {
            return Vec::new();
        }
        self.object_sockets(to_object)
            .iter()
            .copied()
            .filter(|def| {
                def.dir == SocketDir::In
                    && self.sockets_compatible_for_link(from_object, from_socket, to_object, def.key)
            })
            .collect()
    }

    /// Output sockets on `from_object` that can drive `(to_object, to_socket)`
    /// without introducing a cycle. Occupancy of the input is ignored so a
    /// wire can move onto a socket it already occupies.
    pub fn compatible_outputs(
        &self,
        to_object: ObjectId,
        to_socket: SocketKey,
        from_object: ObjectId,
    ) -> Vec<SocketDef> {
        if from_object == to_object {
            return Vec::new();
        }
        if self.get_socket(to_object, to_socket, SocketDir::In).is_none() {
            return Vec::new();
        }
        if self.reaches(to_object, from_object) {
            return Vec::new();
        }
        self.object_sockets(from_object)
            .iter()
            .copied()
            .filter(|def| {
                def.dir == SocketDir::Out
                    && self.sockets_compatible_for_link(from_object, def.key, to_object, to_socket)
            })
            .collect()
    }

    /// Which sockets on a new node of `params` can sit on `connection`.
    ///
    /// A matching socket name wins over the first socket of that type, so a
    /// height wire prefers `height` over an earlier `width` socket.
    /// `BlendingEffect` ("Layers") prefers Layer 1 (`image_a`) over its visual
    /// top-layer order in [`node_socket_defs`]. The output keeps the type
    /// already flowing on the wire. An image wired into a mask number continues
    /// from an image output that mask accepts.
    pub fn wire_splice(&self, connection: Connection, params: &NodeParams) -> WireSplice {
        let Some(from_def) = self.get_socket(
            connection.from_object,
            connection.from_socket,
            SocketDir::Out,
        ) else {
            return WireSplice::default();
        };
        let Some(to_def) =
            self.get_socket(connection.to_object, connection.to_socket, SocketDir::In)
        else {
            return WireSplice::default();
        };
        let defs = splice_socket_defs(params);
        let flow = from_def.ty;
        let (in_prefer_first, in_prefer_second) = if matches!(
            params,
            NodeParams::BlendingEffect { .. }
        ) && matches!(
            flow,
            crate::SocketType::Image | crate::SocketType::Any
        ) {
            (SocketKey::IMAGE_A, SocketKey::IMAGE_A)
        } else {
            (connection.from_socket, connection.to_socket)
        };
        WireSplice {
            input: pick_splice_socket(
                &defs,
                SocketDir::In,
                |def| def.ty == flow && socket_defs_compatible(&from_def, def),
                in_prefer_first,
                in_prefer_second,
            )
            .or_else(|| {
                pick_splice_socket(
                    &defs,
                    SocketDir::In,
                    |def| socket_defs_compatible(&from_def, def),
                    in_prefer_first,
                    in_prefer_second,
                )
            }),
            output: pick_splice_socket(
                &defs,
                SocketDir::Out,
                |def| def.ty == flow && socket_defs_compatible(def, &to_def),
                connection.to_socket,
                connection.from_socket,
            )
            .or_else(|| {
                pick_splice_socket(
                    &defs,
                    SocketDir::Out,
                    |def| socket_defs_compatible(def, &to_def),
                    connection.to_socket,
                    connection.from_socket,
                )
            }),
        }
    }

    /// Which sockets on an existing node `node_id` can splice onto `connection`.
    ///
    /// Reuses [`Document::wire_splice`] for socket selection, then rejects when
    /// `node_id` is already an endpoint of `connection`, any chosen splice socket
    /// is already wired, or reconnecting either side would create a cycle.
    pub fn wire_splice_for_node(&self, node_id: ObjectId, connection: Connection) -> WireSplice {
        if connection.from_object == node_id || connection.to_object == node_id {
            return WireSplice::default();
        }
        let Some(Payload::Node(node)) = self.object_payload(node_id) else {
            return WireSplice::default();
        };
        let splice = self.wire_splice(connection, &node.params);
        if !splice.connects() {
            return WireSplice::default();
        }
        if let Some(in_key) = splice.input
            && (self.is_driven(node_id, in_key) || self.reaches(node_id, connection.from_object))
        {
            return WireSplice::default();
        }
        if let Some(out_key) = splice.output
            && (self.has_outgoing_connection(node_id, out_key)
                || self.reaches(connection.to_object, node_id))
        {
            return WireSplice::default();
        }
        splice
    }

    pub fn connections_from(&self, id: ObjectId) -> Vec<(ConnectionId, Connection)> {
        let mut out: Vec<_> = self
            .connections
            .iter()
            .filter(|(_, c)| c.from_object == id)
            .map(|(cid, c)| (cid, *c))
            .collect();
        out.sort_by_key(|(cid, _)| (cid.index(), cid.generation()));
        out
    }

    pub fn connections_to(&self, id: ObjectId) -> Vec<(ConnectionId, Connection)> {
        let mut out: Vec<_> = self
            .connections
            .iter()
            .filter(|(_, c)| c.to_object == id)
            .map(|(cid, c)| (cid, *c))
            .collect();
        out.sort_by_key(|(cid, _)| (cid.index(), cid.generation()));
        out
    }

    pub fn connection_to_input(
        &self,
        id: ObjectId,
        socket: SocketKey,
    ) -> Option<(ConnectionId, Connection)> {
        self.connections
            .iter()
            .find(|(_, c)| c.to_object == id && c.to_socket == socket)
            .map(|(cid, c)| (cid, *c))
    }

    pub fn can_connect(
        &self,
        from_object: ObjectId,
        from_socket: SocketKey,
        to_object: ObjectId,
        to_socket: SocketKey,
    ) -> bool {
        if self.crossing_out_of_group(from_object, to_object).is_some() {
            return self.can_leave_group(from_object, from_socket, to_object, to_socket);
        }
        self.prepare_connection(&Connection {
            from_object,
            from_socket,
            to_object,
            to_socket,
        })
        .is_ok()
    }

    /// Wires `from_socket` into `to_socket`.
    ///
    /// Rejects an unknown socket, a type mismatch, a second connection into
    /// a single input, and any cycle. Chains A -> B -> C are allowed.
    pub fn connect(
        &mut self,
        from_object: ObjectId,
        from_socket: SocketKey,
        to_object: ObjectId,
        to_socket: SocketKey,
    ) -> Result<ConnectionId, DocumentError> {
        let mut connection = Connection {
            from_object,
            from_socket,
            to_object,
            to_socket,
        };
        if let Some(group) = self.crossing_out_of_group(from_object, to_object) {
            if !self.can_leave_group(from_object, from_socket, to_object, to_socket) {
                return Err(self.leave_rejection(from_object, from_socket, to_object, to_socket));
            }
            let key = self.ensure_output_port(group, from_object, from_socket)?;
            connection.from_object = group;
            connection.from_socket = key;
        }
        self.prepare_connection(&connection)?;
        let id = self.connections.insert(connection);
        Ok(id)
    }

    /// Removes a wire. The target's stored payload is left as-is.
    pub fn disconnect(&mut self, id: ConnectionId) -> bool {
        self.connections.remove(id).is_some()
    }

    /// Replaces the stored image asset on an Image object.
    ///
    /// `asset` must already live in the asset store. Replacing the stored asset
    /// updates the object's pixels and bumps its generation.
    pub fn set_image_asset(&mut self, id: ObjectId, asset: AssetId) -> Result<(), DocumentError> {
        let Some(object) = self.objects.get(id) else {
            return Err(DocumentError::MissingObject(id));
        };
        let payload_id = object.payload();
        let current = match self.payloads.get(payload_id).cloned() {
            Some(Payload::Image(image)) => image,
            Some(_) => return Err(DocumentError::NotImage(id)),
            None => return Err(DocumentError::MissingObject(id)),
        };
        if current.asset == asset {
            return Ok(());
        }
        if !self.assets.retain(asset) {
            return Err(DocumentError::MissingAsset);
        }
        if let Some(Payload::Image(image)) = self.payloads.get_mut(payload_id) {
            image.asset = asset;
        }
        self.assets.release(current.asset);
        if let Some(object) = self.objects.get_mut(id) {
            object.bump_generation();
        }
        Ok(())
    }

    /// Replaces a [`Payload::Svg`]'s backing asset and dimensions without recording history.
    pub fn set_svg_asset(
        &mut self,
        id: ObjectId,
        asset: AssetId,
        width: f32,
        height: f32,
    ) -> Result<bool, DocumentError> {
        let Some(object) = self.objects.get(id) else {
            return Err(DocumentError::MissingObject(id));
        };
        let payload_id = object.payload();
        let current = match self.payloads.get(payload_id).cloned() {
            Some(Payload::Svg(svg)) => svg,
            Some(_) => return Err(DocumentError::NotImage(id)),
            None => return Err(DocumentError::MissingObject(id)),
        };
        let same_asset = current.asset == asset;
        let same_size = (current.width - width).abs() < 1e-4
            && (current.height - height).abs() < 1e-4
            && current.preserve_colors;
        if same_asset && same_size {
            return Ok(false);
        }
        if !same_asset && !self.assets.retain(asset) {
            return Err(DocumentError::MissingAsset);
        }
        if let Some(Payload::Svg(svg)) = self.payloads.get_mut(payload_id) {
            svg.asset = asset;
            svg.width = width;
            svg.height = height;
            svg.preserve_colors = true;
        }
        if !same_asset {
            self.assets.release(current.asset);
        }
        if let Some(object) = self.objects.get_mut(id) {
            object.bump_generation();
        }
        Ok(true)
    }

    fn collect_connected_targets(
        &self,
        start_id: ObjectId,
        start_socket: SocketKey,
        wanted_socket: SocketKey,
        accept: impl Fn(&Payload) -> bool,
    ) -> Vec<ObjectId> {
        let mut targets = Vec::new();
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        queue.push_back((start_id, start_socket));
        while let Some((obj_id, out_socket)) = queue.pop_front() {
            if !visited.insert((obj_id, out_socket)) {
                continue;
            }
            for (_, conn) in self.connections_from(obj_id) {
                if conn.from_socket != out_socket {
                    continue;
                }
                let Some(payload) = self.object_payload(conn.to_object) else {
                    continue;
                };
                if matches!(&payload, Payload::Node(n) if matches!(n.params, NodeParams::NodeGroup(_)))
                {
                    let (inputs, _) = self.group_interface_nodes(conn.to_object);
                    for in_id in inputs {
                        queue.push_back((in_id, conn.to_socket));
                    }
                    continue;
                }
                if matches!(&payload, Payload::Node(n) if matches!(n.params, NodeParams::GroupOutput))
                {
                    if let Some(group) = crate::data::nearest_node_group_parent(self, conn.to_object)
                    {
                        queue.push_back((group, conn.to_socket));
                    }
                    continue;
                }
                if let Payload::Node(n) = &payload
                    && let NodeParams::IfElse { condition, .. } = n.params
                {
                    let cond = self.eval_if_else_condition(conn.to_object, condition);
                    let active_branch = if cond {
                        SocketKey::TRUE
                    } else {
                        SocketKey::FALSE
                    };
                    if conn.to_socket == active_branch {
                        queue.push_back((conn.to_object, SocketKey::RESULT));
                    }
                    continue;
                }
                if matches!(&payload, Payload::Node(n) if matches!(n.params, NodeParams::Reroute)) {
                    if conn.to_socket == SocketKey::INPUT {
                        queue.push_back((conn.to_object, SocketKey::OUTPUT));
                    }
                    continue;
                }
                if conn.to_socket == wanted_socket && accept(&payload) {
                    targets.push(conn.to_object);
                }
            }
        }
        targets.sort_by_key(|id| (id.index(), id.generation()));
        targets.dedup();
        targets
    }

    /// Returns all canvas [`Payload::Image`] objects connected to `sink_id`'s `RGBA` output.
    pub fn connected_image_preview_targets(&self, sink_id: ObjectId) -> Vec<ObjectId> {
        self.collect_connected_targets(sink_id, SocketKey::IMAGE, SocketKey::IMAGE, |payload| {
            matches!(payload, Payload::Image(_))
        })
    }

    /// Returns all canvas [`Payload::Path`] objects connected to `source_id`'s `Path` output.
    pub fn connected_path_targets(&self, source_id: ObjectId) -> Vec<ObjectId> {
        self.collect_connected_targets(source_id, SocketKey::PATH, SocketKey::PATH, |payload| {
            matches!(payload, Payload::Path(_))
        })
    }

    /// Returns all canvas [`Payload::Svg`] objects connected to `source_id`'s `Path` output.
    pub fn connected_svg_targets(&self, source_id: ObjectId) -> Vec<ObjectId> {
        self.collect_connected_targets(source_id, SocketKey::PATH, SocketKey::PATH, |payload| {
            matches!(payload, Payload::Svg(_))
        })
    }

    /// Returns all canvas [`Payload::AsciiArtboard`] objects connected to `source_id`'s `Text` output.
    pub fn connected_ascii_targets(&self, source_id: ObjectId) -> Vec<ObjectId> {
        self.collect_connected_targets(source_id, SocketKey::TEXT, SocketKey::TEXT, |payload| {
            matches!(payload, Payload::AsciiArtboard(_))
        })
    }

    /// Returns all canvas text-like objects (`Text`, `Markdown`, `CodeBlock`, `Bookmark`)
    /// connected to `source_id`'s `Text` output.
    pub fn connected_text_targets(&self, source_id: ObjectId) -> Vec<ObjectId> {
        self.collect_connected_targets(source_id, SocketKey::TEXT, SocketKey::TEXT, |payload| {
            matches!(
                payload,
                Payload::Text(_)
                    | Payload::Markdown(_)
                    | Payload::CodeBlock(_)
                    | Payload::Bookmark(_)
            )
        })
    }

    /// Returns all canvas [`Payload::Path`] objects connected to `source_id`'s `Text` output.
    pub fn connected_outline_text_targets(&self, source_id: ObjectId) -> Vec<ObjectId> {
        self.collect_connected_targets(source_id, SocketKey::TEXT, SocketKey::PATH, |payload| {
            matches!(payload, Payload::Path(_))
        })
    }

    /// Returns all canvas [`Payload::Path`] objects connected to `source_id`'s `Background` output.
    pub fn connected_outline_background_targets(&self, source_id: ObjectId) -> Vec<ObjectId> {
        self.collect_connected_targets(
            source_id,
            SocketKey::BACKGROUND,
            SocketKey::PATH,
            |payload| matches!(payload, Payload::Path(_)),
        )
    }

    /// Resolves the incoming `Text` source feeding `node_id`'s `text` input socket.
    ///
    /// If wired to a canvas `Payload::Text` object (directly or through a Node Group),
    /// returns its full styled [`Text`] payload; otherwise evaluates lightweight
    /// text/scalar outputs into a default [`Text`] box.
    pub fn connected_text_source(&self, node_id: ObjectId) -> Option<(ObjectId, crate::Text)> {
        let (from_object, from_socket) = self.effective_input(node_id, SocketKey::TEXT)?;
        if let Some(Payload::Text(text)) = self.object_payload(from_object) {
            return Some((from_object, text));
        }
        let val = self.eval_lightweight_output(from_object, from_socket)?;
        Some((from_object, crate::Text::new(val.format_compact())))
    }

    /// Evaluates a `Color` output socket, resolving through Node Group boundaries and
    /// falling back to an unwired Group Input color default when applicable.
    pub fn eval_color_output(&self, id: ObjectId, socket: SocketKey) -> Option<crate::Rgba> {
        let (obj, sock) = self.resolve_output_portal(id, socket)?;
        match self.object_payload(obj)? {
            Payload::Text(text) if sock == SocketKey::COLOR => Some(text.color),
            Payload::ColorPalette(pal) => sock
                .palette_color_index()
                .and_then(|idx| pal.swatches.get(idx))
                .map(|swatch| swatch.color),
            Payload::Node(node) => match &node.params {
                NodeParams::Color {
                    r,
                    g,
                    b,
                    a,
                    is_gradient,
                    gradient,
                } if sock == SocketKey::COLOR => {
                    if *is_gradient {
                        let [sr, sg, sb, sa] = gradient.sample(0.5);
                        Some(crate::Rgba {
                            r: sr as f32 / 255.0,
                            g: sg as f32 / 255.0,
                            b: sb as f32 / 255.0,
                            a: sa as f32 / 255.0,
                        })
                    } else {
                        Some(crate::Rgba {
                            r: *r,
                            g: *g,
                            b: *b,
                            a: *a,
                        })
                    }
                }
                NodeParams::ColorRamp(ramp) if sock == SocketKey::COLOR => {
                    let fac = self
                        .effective_input(obj, SocketKey::FACTOR)
                        .and_then(|(src, src_sock)| self.eval_lightweight_output(src, src_sock))
                        .and_then(|v| v.as_number())
                        .unwrap_or(ramp.factor);
                    let [r, g, b, a] = ramp.evaluate(fac);
                    Some(crate::Rgba { r, g, b, a })
                }
                NodeParams::NodeGroup(data) => data.port(sock).and_then(|port| port.default_rgba()),
                NodeParams::IfElse {
                    data_type: crate::SocketType::Color,
                    condition,
                    true_value,
                    false_value,
                } if sock == SocketKey::RESULT => {
                    let cond = self.eval_if_else_condition(obj, *condition);
                    let branch = if cond { true_value } else { false_value };
                    match branch {
                        crate::GroupPortValue::Color([r, g, b, a]) => Some(crate::Rgba::new(
                            r.clamp(0.0, 1.0),
                            g.clamp(0.0, 1.0),
                            b.clamp(0.0, 1.0),
                            a.clamp(0.0, 1.0),
                        )),
                        _ => Some(crate::Rgba::new(1.0, 1.0, 1.0, 1.0)),
                    }
                }
                NodeParams::ParseText {
                    target: crate::ParseTextTarget::Color,
                    text,
                    fallback_color,
                    ..
                } if sock == SocketKey::VALUE => {
                    let mut stack = HashSet::new();
                    let raw = self
                        .wired_text(obj, SocketKey::TEXT, &mut stack)
                        .unwrap_or_else(|| text.clone());
                    let fb = self
                        .effective_input(obj, SocketKey::FALLBACK)
                        .and_then(|(src, src_sock)| self.eval_color_output(src, src_sock))
                        .map(|c| [c.r, c.g, c.b, c.a])
                        .unwrap_or(*fallback_color);
                    let (rgba, _) = crate::eval_parse_color(&raw, fb);
                    Some(crate::Rgba::new(rgba[0], rgba[1], rgba[2], rgba[3]))
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Returns all upstream objects feeding `sink` (including `sink`) in deterministic
    /// topological order (upstream dependencies before dependents).
    pub fn upstream_subgraph(&self, sink: ObjectId) -> Vec<ObjectId> {
        let mut order = Vec::new();
        let mut visited = HashSet::new();
        let mut stack = HashSet::new();
        self.visit_upstream(sink, sink, &mut visited, &mut stack, &mut order);
        order
    }

    fn visit_upstream(
        &self,
        sink: ObjectId,
        id: ObjectId,
        visited: &mut HashSet<ObjectId>,
        stack: &mut HashSet<ObjectId>,
        order: &mut Vec<ObjectId>,
    ) {
        if visited.contains(&id) || !stack.insert(id) {
            return;
        }
        let Some(payload) = self.object_payload(id) else {
            stack.remove(&id);
            return;
        };
        // A canvas Image object is a stored-asset boundary for upstream evaluation:
        // do not pull its incoming preview wire into downstream subgraphs.
        if !(id != sink && matches!(payload, Payload::Image(_))) {
            for source in self.flow_sources(id) {
                self.visit_upstream(sink, source, visited, stack, order);
            }
        }
        stack.remove(&id);
        visited.insert(id);
        order.push(id);
    }

    /// Returns all downstream [`NodeKind::ImageOutput`] sink objects reachable from `start`.
    pub fn downstream_sinks(&self, start: ObjectId) -> Vec<ObjectId> {
        let mut sinks = Vec::new();
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        queue.push_back(start);
        while let Some(id) = queue.pop_front() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(Payload::Node(node)) = self.object_payload(id)
                && node.kind() == NodeKind::ImageOutput
            {
                sinks.push(id);
            }
            for target in self.flow_targets(id) {
                queue.push_back(target);
            }
        }
        sinks.sort_by_key(|id| (id.index(), id.generation()));
        sinks
    }

    /// Synchronously evaluates lightweight scalar/text outputs (`Value`, `Math`,
    /// image pixel width/height and name, `Path.{width,height}`, `Text.text`).
    ///
    /// An image object's width and height are the encoded pixel size, not the
    /// rectangle drawn on the canvas.
    pub fn eval_lightweight_output(&self, id: ObjectId, socket: SocketKey) -> Option<ScalarValue> {
        let mut stack = HashSet::new();
        self.eval_lightweight_inner(id, socket, &mut stack)
    }

    /// File name (no extension) an Output Image sink saves under: the wired name
    /// input when present, otherwise the authored file_name. None keeps the chosen path as is.
    pub fn output_file_name(&self, id: ObjectId) -> Option<String> {
        let Some(Payload::Node(node)) = self.object_payload(id) else {
            return None;
        };
        let NodeParams::ImageOutput(settings) = &node.params else {
            return None;
        };
        if self.effective_input(id, SocketKey::NAME).is_some() {
            if let Some(ScalarValue::Text(text)) =
                self.eval_lightweight_output_input(id, SocketKey::NAME)
            {
                return crate::data::OutputSettings::sanitize_file_stem(&text);
            }
        }
        crate::data::OutputSettings::sanitize_file_stem(&settings.file_name)
    }

    fn eval_lightweight_output_input(&self, id: ObjectId, socket: SocketKey) -> Option<ScalarValue> {
        let (src, sock) = self.effective_input(id, socket)?;
        self.eval_lightweight_output(src, sock)
    }
    pub(crate) fn eval_lightweight_inner(
        &self,
        id: ObjectId,
        socket: SocketKey,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> Option<ScalarValue> {
        if !stack.insert((id, socket)) {
            return None;
        }
        let result = (|| {
            let obj = self.object(id)?;
            let payload = self.payload(obj.payload())?;
            match (&payload, socket) {
                (Payload::Image(img), s) if s == SocketKey::WIDTH || s == SocketKey::HEIGHT => {
                    let (w, h) = self.asset_pixel_size(img.asset)?;
                    let axis = if s == SocketKey::WIDTH { w } else { h };
                    Some(ScalarValue::Number(axis as f32))
                }
                (Payload::Image(_), s) if s == SocketKey::NAME => {
                    Some(ScalarValue::Text(obj.name().to_string()))
                }
                (Payload::Path(path), s) if s == SocketKey::WIDTH => Some(ScalarValue::Number(
                    path.size().x * obj.transform().scale.x.abs(),
                )),
                (Payload::Path(path), s) if s == SocketKey::HEIGHT => Some(ScalarValue::Number(
                    path.size().y * obj.transform().scale.y.abs(),
                )),
                (
                    Payload::Draw(_) | Payload::Line(_) | Payload::ComicGrid(_),
                    s,
                ) if s == SocketKey::WIDTH => Some(ScalarValue::Number(
                    payload.size().x * obj.transform().scale.x.abs(),
                )),
                (
                    Payload::Draw(_) | Payload::Line(_) | Payload::ComicGrid(_),
                    s,
                ) if s == SocketKey::HEIGHT => Some(ScalarValue::Number(
                    payload.size().y * obj.transform().scale.y.abs(),
                )),
                (Payload::Text(text), s) if s == SocketKey::TEXT => {
                    Some(ScalarValue::Text(text.content.to_string()))
                }
                (Payload::CodeBlock(code), s) if s == SocketKey::TEXT => {
                    Some(ScalarValue::Text(code.code.to_string()))
                }
                (Payload::Markdown(md), s) if s == SocketKey::TEXT => {
                    Some(ScalarValue::Text(md.markdown.to_string()))
                }
                (Payload::Bookmark(bm), s) if s == SocketKey::TEXT => {
                    Some(ScalarValue::Text(bm.label.to_string()))
                }
                (Payload::AsciiArtboard(ascii), s) if s == SocketKey::TEXT => {
                    Some(ScalarValue::Text(ascii.copy_text_raw()))
                }
                (Payload::AsciiArtboard(ascii), s) if s == SocketKey::WIDTH => {
                    Some(ScalarValue::Number(ascii.grid_width as f32))
                }
                (Payload::AsciiArtboard(ascii), s) if s == SocketKey::HEIGHT => {
                    Some(ScalarValue::Number(ascii.grid_height as f32))
                }
                (Payload::Node(node), s) => match (&node.params, s) {
                    (NodeParams::Value { value }, key) if key == SocketKey::VALUE => {
                        Some(ScalarValue::Number(*value))
                    }
                    (NodeParams::ImageToAscii(opts), key)
                        if key == SocketKey::WIDTH || key == SocketKey::HEIGHT =>
                    {
                        let (img_w, img_h) =
                            self.eval_wired_image_full_dims(id, SocketKey::IMAGE, stack)?;
                        let mut eff_opts = opts.clone();
                        let width = self.eval_number_input(
                            id,
                            SocketKey::WIDTH,
                            opts.width as f32,
                            stack,
                        );
                        eff_opts.width = width
                            .round()
                            .clamp(4.0, crate::data::AsciiArtboard::MAX_GRID_DIM as f32)
                            as usize;
                        let (out_w, out_h) = crate::data::ascii_convert::compute_ascii_image_dims(
                            img_w, img_h, &eff_opts,
                        );
                        Some(ScalarValue::Number(if key == SocketKey::WIDTH {
                            out_w as f32
                        } else {
                            out_h as f32
                        }))
                    }
                    (NodeParams::Math { op, a, b, c, clamp }, key) if key == SocketKey::RESULT => {
                        let a_val = self.eval_number_input(id, SocketKey::A, *a, stack);
                        let b_val = self.eval_number_input(id, SocketKey::B, *b, stack);
                        let c_val = self.eval_number_input(id, SocketKey::C, *c, stack);
                        Some(ScalarValue::Number(op.eval3(a_val, b_val, c_val, *clamp)))
                    }
                    (
                        NodeParams::VectorMath {
                            op,
                            a,
                            b,
                            c,
                            scale,
                            ..
                        },
                        key,
                    ) if (key == SocketKey::RESULT && op.is_scalar_output())
                        || (key == SocketKey::VECTOR && !op.is_scalar_output()) =>
                    {
                        let (ax, ay) =
                            self.eval_vec2_input(id, SocketKey::VECTOR_A, (a[0], a[1]), stack);
                        let (bx, by) =
                            self.eval_vec2_input(id, SocketKey::VECTOR_B, (b[0], b[1]), stack);
                        let (cx, cy) =
                            self.eval_vec2_input(id, SocketKey::VECTOR_C, (c[0], c[1]), stack);
                        let eff_a = [ax, ay, a[2]];
                        let eff_b = [bx, by, b[2]];
                        let eff_c = [cx, cy, c[2]];
                        if key == SocketKey::RESULT {
                            Some(ScalarValue::Number(op.eval_scalar(eff_a, eff_b)))
                        } else {
                            let eff_scale =
                                self.eval_number_input(id, SocketKey::SCALE, *scale, stack);
                            let v = op.eval_vec(eff_a, eff_b, eff_c, eff_scale);
                            Some(ScalarValue::Vec2(v[0], v[1]))
                        }
                    }
                    (
                        NodeParams::MapRange {
                            interpolation,
                            clamp,
                            value,
                            from_min,
                            from_max,
                            to_min,
                            to_max,
                            steps,
                        },
                        key,
                    ) if key == SocketKey::RESULT => {
                        let v = self.eval_number_input(id, SocketKey::VALUE, *value, stack);
                        let fmin =
                            self.eval_number_input(id, SocketKey::FROM_MIN, *from_min, stack);
                        let fmax =
                            self.eval_number_input(id, SocketKey::FROM_MAX, *from_max, stack);
                        let tmin = self.eval_number_input(id, SocketKey::TO_MIN, *to_min, stack);
                        let tmax = self.eval_number_input(id, SocketKey::TO_MAX, *to_max, stack);
                        let st = self.eval_number_input(id, SocketKey::STEPS, *steps, stack);
                        Some(ScalarValue::Number(eval_map_range(
                            *interpolation,
                            *clamp,
                            v,
                            fmin,
                            fmax,
                            tmin,
                            tmax,
                            st,
                        )))
                    }
                    (
                        NodeParams::Clamp {
                            mode,
                            value,
                            min,
                            max,
                        },
                        key,
                    ) if key == SocketKey::RESULT => {
                        let v = self.eval_number_input(id, SocketKey::VALUE, *value, stack);
                        let lo = self.eval_number_input(id, SocketKey::MIN, *min, stack);
                        let hi = self.eval_number_input(id, SocketKey::MAX, *max, stack);
                        Some(ScalarValue::Number(eval_clamp(*mode, v, lo, hi)))
                    }
                    (NodeParams::Sum, key) if key == SocketKey::SUM => {
                        let total: f32 = self
                            .input_feeds(id)
                            .into_iter()
                            .filter(|(socket, _, _)| *socket == SocketKey::VALUES)
                            .filter_map(|(_, object, socket)| {
                                self.eval_lightweight_inner(object, socket, stack)
                                    .and_then(|v| v.as_number())
                            })
                            .sum();
                        Some(ScalarValue::Number(total))
                    }
                    (NodeParams::Boolean { value }, key) if key == SocketKey::VALUE => {
                        Some(ScalarValue::Bool(*value))
                    }
                    (NodeParams::Text { value }, key) if key == SocketKey::TEXT => {
                        Some(ScalarValue::Text(value.clone()))
                    }
                    (
                        NodeParams::ToText {
                            data_type,
                            number,
                            bool_val,
                            vec2,
                            color,
                            decimals,
                            pad_width,
                            color_format,
                        },
                        key,
                    ) if key == SocketKey::TEXT => {
                        let out = match data_type {
                            crate::ToTextDataType::Number => {
                                let v = self.eval_number_input(id, SocketKey::VALUE, *number, stack);
                                let dec = self
                                    .eval_number_input(
                                        id,
                                        SocketKey::DECIMALS,
                                        *decimals as f32,
                                        stack,
                                    )
                                    .round() as i32;
                                crate::eval_to_text_number(v, dec, *pad_width)
                            }
                            crate::ToTextDataType::Bool => {
                                let b = self.eval_bool_input(id, SocketKey::VALUE, *bool_val, stack);
                                crate::eval_to_text_bool(b)
                            }
                            crate::ToTextDataType::Vec2 => {
                                let (vx, vy) = self.eval_vec2_input(
                                    id,
                                    SocketKey::VALUE,
                                    (vec2[0], vec2[1]),
                                    stack,
                                );
                                let dec = self
                                    .eval_number_input(
                                        id,
                                        SocketKey::DECIMALS,
                                        *decimals as f32,
                                        stack,
                                    )
                                    .round() as i32;
                                crate::eval_to_text_vec2(vx, vy, dec)
                            }
                            crate::ToTextDataType::Color => {
                                let rgba = self
                                    .effective_input(id, SocketKey::VALUE)
                                    .and_then(|(src, sock)| self.eval_color_output(src, sock))
                                    .map(|c| [c.r, c.g, c.b, c.a])
                                    .unwrap_or(*color);
                                crate::eval_to_text_color(rgba, *color_format)
                            }
                        };
                        Some(ScalarValue::Text(out))
                    }
                    (
                        NodeParams::ParseText {
                            target,
                            text,
                            fallback_num,
                            fallback_bool,
                            fallback_color,
                        },
                        key,
                    ) if key == SocketKey::VALUE || key == SocketKey::VALID => {
                        let raw = self
                            .wired_text(id, SocketKey::TEXT, stack)
                            .unwrap_or_else(|| text.clone());
                        match target {
                            crate::ParseTextTarget::Number => {
                                let fb = self.eval_number_input(
                                    id,
                                    SocketKey::FALLBACK,
                                    *fallback_num,
                                    stack,
                                );
                                let (v, valid) = crate::eval_parse_number(&raw, fb);
                                if key == SocketKey::VALID {
                                    Some(ScalarValue::Bool(valid))
                                } else {
                                    Some(ScalarValue::Number(v))
                                }
                            }
                            crate::ParseTextTarget::Bool => {
                                let fb = self.eval_bool_input(
                                    id,
                                    SocketKey::FALLBACK,
                                    *fallback_bool,
                                    stack,
                                );
                                let (b, valid) = crate::eval_parse_bool(&raw, fb);
                                if key == SocketKey::VALID {
                                    Some(ScalarValue::Bool(valid))
                                } else {
                                    Some(ScalarValue::Bool(b))
                                }
                            }
                            crate::ParseTextTarget::Color => {
                                let (_, valid) = crate::eval_parse_color(&raw, *fallback_color);
                                if key == SocketKey::VALID {
                                    Some(ScalarValue::Bool(valid))
                                } else {
                                    None
                                }
                            }
                        }
                    }
                    (
                        NodeParams::JoinText {
                            delimiter,
                            skip_empty,
                        },
                        key,
                    ) if key == SocketKey::TEXT => {
                        let delim = self
                            .wired_text(id, SocketKey::DELIMITER, stack)
                            .unwrap_or_else(|| delimiter.clone());
                        let parts: Vec<String> = self
                            .input_feeds(id)
                            .into_iter()
                            .filter(|(sock, _, _)| *sock == SocketKey::TEXTS)
                            .filter_map(|(_, object, socket)| {
                                self.eval_lightweight_inner(object, socket, stack)
                                    .map(|v| match v {
                                        ScalarValue::Text(s) => s,
                                        other => other.format_compact(),
                                    })
                            })
                            .collect();
                        Some(ScalarValue::Text(crate::eval_join_text(
                            &parts,
                            &delim,
                            *skip_empty,
                        )))
                    }
                    (
                        NodeParams::TextTemplate {
                            template,
                            slot_count,
                            slot_defaults,
                        },
                        key,
                    ) if key == SocketKey::TEXT => {
                        let tpl = self
                            .wired_text(id, SocketKey::TEMPLATE, stack)
                            .unwrap_or_else(|| template.clone());
                        let count = (*slot_count).clamp(1, crate::MAX_TEMPLATE_SLOTS);
                        let mut slots = Vec::with_capacity(count);
                        for (i, slot_key) in SocketKey::TEMPLATE_SLOTS[..count].iter().enumerate() {
                            let val = if let Some((src, src_sock)) =
                                self.effective_input(id, *slot_key)
                            {
                                if let Some(def) = self.get_socket(src, src_sock, SocketDir::Out)
                                    && def.ty == crate::SocketType::Color
                                    && let Some(c) = self.eval_color_output(src, src_sock)
                                {
                                    crate::eval_to_text_color(
                                        [c.r, c.g, c.b, c.a],
                                        crate::ToTextColorFormat::Hex,
                                    )
                                } else {
                                    self.eval_lightweight_inner(src, src_sock, stack)
                                        .map(|v| match v {
                                            ScalarValue::Text(s) => s,
                                            other => other.format_compact(),
                                        })
                                        .unwrap_or_default()
                                }
                            } else {
                                slot_defaults.get(i).cloned().unwrap_or_default()
                            };
                            slots.push(val);
                        }
                        Some(ScalarValue::Text(crate::eval_template(&tpl, &slots)))
                    }
                    (
                        NodeParams::ReplaceText {
                            text,
                            find,
                            replace,
                            use_regex,
                            case_sensitive,
                            replace_all,
                        },
                        key,
                    ) if key == SocketKey::TEXT || key == SocketKey::COUNT => {
                        let src = self
                            .wired_text(id, SocketKey::TEXT, stack)
                            .unwrap_or_else(|| text.clone());
                        let f = self
                            .wired_text(id, SocketKey::FIND, stack)
                            .unwrap_or_else(|| find.clone());
                        let r = self
                            .wired_text(id, SocketKey::REPLACE, stack)
                            .unwrap_or_else(|| replace.clone());
                        let (out, count) = crate::eval_replace_text(
                            &src,
                            &f,
                            &r,
                            *use_regex,
                            *case_sensitive,
                            *replace_all,
                        );
                        if key == SocketKey::COUNT {
                            Some(ScalarValue::Number(count as f32))
                        } else {
                            Some(ScalarValue::Text(out))
                        }
                    }
                    (NodeParams::TextTransform { op, text, width }, key)
                        if key == SocketKey::TEXT =>
                    {
                        let src = self
                            .wired_text(id, SocketKey::TEXT, stack)
                            .unwrap_or_else(|| text.clone());
                        let w = if op.uses_width() {
                            self.eval_number_input(id, SocketKey::WIDTH, *width as f32, stack)
                                .round()
                                .clamp(1.0, crate::MAX_TEXT_WRAP_WIDTH as f32)
                                as u32
                        } else {
                            *width
                        };
                        Some(ScalarValue::Text(crate::eval_text_transform(*op, &src, w)))
                    }
                    (
                        NodeParams::SliceSplitText {
                            mode,
                            text,
                            start,
                            length,
                            delimiter,
                            index,
                            pattern,
                        },
                        key,
                    ) if key == SocketKey::TEXT
                        || key == SocketKey::COUNT
                        || key == SocketKey::FOUND =>
                    {
                        let src = self
                            .wired_text(id, SocketKey::TEXT, stack)
                            .unwrap_or_else(|| text.clone());
                        let s = self
                            .eval_number_input(id, SocketKey::START, *start as f32, stack)
                            .round() as i32;
                        let len = self
                            .eval_number_input(id, SocketKey::LENGTH, *length as f32, stack)
                            .round() as i32;
                        let delim = self
                            .wired_text(id, SocketKey::DELIMITER, stack)
                            .unwrap_or_else(|| delimiter.clone());
                        let idx = self
                            .eval_number_input(id, SocketKey::INDEX, *index as f32, stack)
                            .round() as i32;
                        let pat = self
                            .wired_text(id, SocketKey::PATTERN, stack)
                            .unwrap_or_else(|| pattern.clone());
                        let (out, count, found) =
                            crate::eval_slice_split(*mode, &src, s, len, &delim, idx, &pat);
                        if key == SocketKey::COUNT {
                            Some(ScalarValue::Number(count as f32))
                        } else if key == SocketKey::FOUND {
                            Some(ScalarValue::Bool(found))
                        } else {
                            Some(ScalarValue::Text(out))
                        }
                    }
                    (NodeParams::TextInfo { text }, key)
                        if key == SocketKey::CHARS
                            || key == SocketKey::WORDS
                            || key == SocketKey::LINES
                            || key == SocketKey::EMPTY =>
                    {
                        let src = self
                            .wired_text(id, SocketKey::TEXT, stack)
                            .unwrap_or_else(|| text.clone());
                        let (chars, words, lines, empty) = crate::eval_text_info(&src);
                        if key == SocketKey::CHARS {
                            Some(ScalarValue::Number(chars as f32))
                        } else if key == SocketKey::WORDS {
                            Some(ScalarValue::Number(words as f32))
                        } else if key == SocketKey::LINES {
                            Some(ScalarValue::Number(lines as f32))
                        } else {
                            Some(ScalarValue::Bool(empty))
                        }
                    }
                    (
                        NodeParams::TextMatch {
                            op,
                            text,
                            pattern,
                            case_sensitive,
                        },
                        key,
                    ) if key == SocketKey::RESULT
                        || key == SocketKey::INDEX
                        || key == SocketKey::COUNT =>
                    {
                        let src = self
                            .wired_text(id, SocketKey::TEXT, stack)
                            .unwrap_or_else(|| text.clone());
                        let pat = if op.uses_pattern() {
                            self.wired_text(id, SocketKey::PATTERN, stack)
                                .unwrap_or_else(|| pattern.clone())
                        } else {
                            String::new()
                        };
                        let (matched, idx, count) =
                            crate::eval_text_match(*op, &src, &pat, *case_sensitive);
                        if key == SocketKey::RESULT {
                            Some(ScalarValue::Bool(matched))
                        } else if key == SocketKey::INDEX {
                            Some(ScalarValue::Number(idx as f32))
                        } else {
                            Some(ScalarValue::Number(count as f32))
                        }
                    }
                    (NodeParams::Prompt { text, .. }, key) if key == SocketKey::TEXT => {
                        Some(ScalarValue::Text(text.clone()))
                    }
                    (NodeParams::Ai(ai), key) if key == SocketKey::TEXT => {
                        Some(ScalarValue::Text(ai.last_text.clone()))
                    }
                    (NodeParams::Ai(ai), key) if key == SocketKey::ANY => {
                        let s = if !ai.last_any.is_empty() {
                            &ai.last_any
                        } else if !ai.last_text.is_empty() {
                            &ai.last_text
                        } else {
                            &ai.last_svg
                        };
                        Some(ScalarValue::Text(s.clone()))
                    }
                    (NodeParams::Logic { op, a, b }, key) if key == SocketKey::RESULT => {
                        let a_val = self.eval_bool_input(id, SocketKey::A, *a, stack);
                        let b_val = if op.arity() == 1 {
                            false
                        } else {
                            self.eval_bool_input(id, SocketKey::B, *b, stack)
                        };
                        Some(ScalarValue::Bool(op.eval(a_val, b_val)))
                    }
                    (
                        NodeParams::Compare {
                            data_type,
                            op,
                            vec_mode,
                            epsilon,
                            a_num,
                            b_num,
                            a_vec,
                            b_vec,
                            a_color,
                            b_color,
                            a_text,
                            b_text,
                        },
                        key,
                    ) if key == SocketKey::RESULT => {
                        let eps = if op.uses_epsilon(*data_type) {
                            self.eval_number_input(id, SocketKey::EPSILON, *epsilon, stack)
                        } else {
                            *epsilon
                        };
                        let res = match data_type {
                            crate::CompareDataType::Number => {
                                let av = self.eval_number_input(id, SocketKey::A, *a_num, stack);
                                let bv = self.eval_number_input(id, SocketKey::B, *b_num, stack);
                                crate::eval_compare_number(*op, av, bv, eps)
                            }
                            crate::CompareDataType::Vec2 => {
                                let av = self.eval_vec2_input(
                                    id,
                                    SocketKey::A,
                                    (a_vec[0], a_vec[1]),
                                    stack,
                                );
                                let bv = self.eval_vec2_input(
                                    id,
                                    SocketKey::B,
                                    (b_vec[0], b_vec[1]),
                                    stack,
                                );
                                crate::eval_compare_vec2(*op, *vec_mode, av, bv, eps)
                            }
                            crate::CompareDataType::Color => {
                                let av = self
                                    .effective_input(id, SocketKey::A)
                                    .and_then(|(src, sock)| self.eval_color_output(src, sock))
                                    .map(|c| [c.r, c.g, c.b, c.a])
                                    .unwrap_or(*a_color);
                                let bv = self
                                    .effective_input(id, SocketKey::B)
                                    .and_then(|(src, sock)| self.eval_color_output(src, sock))
                                    .map(|c| [c.r, c.g, c.b, c.a])
                                    .unwrap_or(*b_color);
                                crate::eval_compare_color(*op, av, bv, eps)
                            }
                            crate::CompareDataType::Text => {
                                let av = self
                                    .wired_text(id, SocketKey::A, stack)
                                    .unwrap_or_else(|| a_text.clone());
                                let bv = self
                                    .wired_text(id, SocketKey::B, stack)
                                    .unwrap_or_else(|| b_text.clone());
                                crate::eval_compare_text(*op, &av, &bv)
                            }
                        };
                        Some(ScalarValue::Bool(res))
                    }
                    (
                        NodeParams::IfElse {
                            data_type,
                            condition,
                            true_value,
                            false_value,
                        },
                        key,
                    ) if key == SocketKey::RESULT => {
                        let cond = self.eval_if_else_condition_inner(id, *condition, stack);
                        let (branch_key, inline) = if cond {
                            (SocketKey::TRUE, true_value)
                        } else {
                            (SocketKey::FALSE, false_value)
                        };
                        if let Some((from_object, from_socket)) =
                            self.effective_input(id, branch_key)
                        {
                            if from_object == id && from_socket == key {
                                return inline_port_value_to_scalar(*data_type, inline);
                            }
                            self.eval_lightweight_inner(from_object, from_socket, stack)
                        } else {
                            inline_port_value_to_scalar(*data_type, inline)
                        }
                    }
                    (NodeParams::VectorXy { mode, x, y }, key) => {
                        let (vx, vy) = match mode {
                            VectorXyMode::Separate => {
                                self.eval_vec2_input(id, SocketKey::VECTOR, (*x, *y), stack)
                            }
                            VectorXyMode::Combine => (
                                self.eval_number_input(id, SocketKey::X, *x, stack),
                                self.eval_number_input(id, SocketKey::Y, *y, stack),
                            ),
                        };
                        if key == SocketKey::X {
                            Some(ScalarValue::Number(vx))
                        } else if key == SocketKey::Y {
                            Some(ScalarValue::Number(vy))
                        } else if key == SocketKey::VECTOR {
                            Some(ScalarValue::Vec2(vx, vy))
                        } else {
                            None
                        }
                    }
                    (NodeParams::Output, key) if key == SocketKey::INPUT => {
                        let (from_object, from_socket) =
                            self.effective_input(id, SocketKey::INPUT)?;
                        self.eval_lightweight_inner(from_object, from_socket, stack)
                    }
                    (NodeParams::Reroute, key) if key == SocketKey::OUTPUT => {
                        let (from_object, from_socket) =
                            self.effective_input(id, SocketKey::INPUT)?;
                        self.eval_lightweight_inner(from_object, from_socket, stack)
                    }
                    (NodeParams::NodeGroup(data), key) => {
                        let port = data.port(key)?;
                        if port.dir == SocketDir::Out {
                            let (src, sock) = self.resolve_output_portal(id, key)?;
                            if src == id && sock == key {
                                return None;
                            }
                            self.eval_lightweight_inner(src, sock, stack)
                        } else if let Some((_, conn)) = self.connection_to_input(id, key) {
                            let (src, sock) =
                                self.resolve_output_portal(conn.from_object, conn.from_socket)?;
                            if src == id && sock == key {
                                return port.default_scalar_value();
                            }
                            self.eval_lightweight_inner(src, sock, stack)
                        } else {
                            port.default_scalar_value()
                        }
                    }
                    (NodeParams::GroupInput, key) => {
                        let group = crate::data::nearest_node_group_parent(self, id)?;
                        self.eval_lightweight_inner(group, key, stack)
                    }
                    (NodeParams::GroupOutput, key) => {
                        let (src, sock) = self.effective_input(id, key)?;
                        self.eval_lightweight_inner(src, sock, stack)
                    }
                    (NodeParams::TextToImage(stored), key)
                        if key == SocketKey::WIDTH || key == SocketKey::HEIGHT =>
                    {
                        let (w, h) = self.text_to_image_resolved_dims(id, stored, stack)?;
                        Some(ScalarValue::Number(if key == SocketKey::WIDTH {
                            w as f32
                        } else {
                            h as f32
                        }))
                    }
                    (NodeParams::ImageToText(ocr), key) if key == SocketKey::TEXT => {
                        Some(ScalarValue::Text(ocr.last_text.clone()))
                    }
                    (NodeParams::ImageInput { source }, key)
                        if key == SocketKey::WIDTH || key == SocketKey::HEIGHT =>
                    {
                        let (w, h) = self.image_input_pixel_size(source)?;
                        let axis = if key == SocketKey::WIDTH { w } else { h };
                        Some(ScalarValue::Number(axis as f32))
                    }
                    (NodeParams::ImageInput { source }, key) if key == SocketKey::NAME => {
                        self.image_input_name(source).map(ScalarValue::Text)
                    }
                    (NodeParams::Blank { .. }, key) => {
                        let stored = node.params.clone();
                        self.blank_scalar_output(id, &stored, key, stack)
                    }
                    (NodeParams::Rasterize { scale }, key)
                        if key == SocketKey::WIDTH || key == SocketKey::HEIGHT =>
                    {
                        let (w, h) = self.rasterize_output_size(id, *scale)?;
                        if key == SocketKey::WIDTH {
                            Some(ScalarValue::Number(w as f32))
                        } else {
                            Some(ScalarValue::Number(h as f32))
                        }
                    }
                    (NodeParams::ImageOutput(_), key)
                        if key == SocketKey::WIDTH
                            || key == SocketKey::HEIGHT
                            || key == SocketKey::VECTOR =>
                    {
                        let (w, h) = self.eval_image_full_dims(id, stack)?;
                        if key == SocketKey::WIDTH {
                            Some(ScalarValue::Number(w as f32))
                        } else if key == SocketKey::HEIGHT {
                            Some(ScalarValue::Number(h as f32))
                        } else {
                            Some(ScalarValue::Vec2(w as f32, h as f32))
                        }
                    }
                    _ => None,
                },
                _ => None,
            }
        })();
        stack.remove(&(id, socket));
        result
    }

    fn eval_bool_input(
        &self,
        id: ObjectId,
        socket: SocketKey,
        fallback: bool,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> bool {
        let Some((from_object, from_socket)) = self.effective_input(id, socket) else {
            return fallback;
        };
        match self.eval_lightweight_inner(from_object, from_socket, stack) {
            Some(ScalarValue::Bool(v)) => v,
            Some(ScalarValue::Number(n)) => n.abs() > 1e-4,
            _ => fallback,
        }
    }

    fn eval_vec2_input(
        &self,
        id: ObjectId,
        socket: SocketKey,
        fallback: (f32, f32),
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> (f32, f32) {
        let Some((from_object, from_socket)) = self.effective_input(id, socket) else {
            return fallback;
        };
        self.eval_lightweight_inner(from_object, from_socket, stack)
            .and_then(|v| v.as_vec2())
            .unwrap_or(fallback)
    }

    pub fn image_input_pixel_size(&self, source: &str) -> Option<(u32, u32)> {
        match ImageInputSource::parse(source) {
            ImageInputSource::Empty => None,
            ImageInputSource::Path(path) => image::image_dimensions(path).ok(),
            ImageInputSource::Canvas { index, generation } => {
                let (id, _) = self
                    .iter_objects()
                    .find(|(id, _)| id.index() == index && id.generation() == generation)?;
                let crate::data::payload::Payload::Image(img) = self.object_payload(id)? else {
                    return None;
                };
                self.asset_pixel_size(img.asset)
            }
        }
    }

    fn image_input_name(&self, source: &str) -> Option<String> {
        match ImageInputSource::parse(source) {
            ImageInputSource::Empty => None,
            ImageInputSource::Path(path) => {
                let p = std::path::Path::new(&path);
                p.file_stem()
                    .or_else(|| p.file_name())
                    .and_then(|s| s.to_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            }
            ImageInputSource::Canvas { index, generation } => {
                let (_, obj) = self
                    .iter_objects()
                    .find(|(id, _)| id.index() == index && id.generation() == generation)?;
                if !matches!(self.payload(obj.payload()), Some(Payload::Image(_))) {
                    return None;
                }
                Some(obj.name().to_string())
            }
        }
    }

    /// Full pixel size of the image wired into `socket`.
    pub fn wired_image_pixel_size(&self, id: ObjectId, socket: SocketKey) -> Option<(u32, u32)> {
        let mut stack = HashSet::new();
        self.eval_wired_image_full_dims(id, socket, &mut stack)
    }

    /// Encoded pixel size of an image object. The canvas frame and transform are ignored.
    pub fn image_pixel_size(&self, id: ObjectId) -> Option<(u32, u32)> {
        let Payload::Image(img) = self.object_payload(id)? else {
            return None;
        };
        self.asset_pixel_size(img.asset)
    }

    /// Pixel size of an encoded asset. This ignores the object's canvas frame.
    fn asset_pixel_size(&self, asset: AssetId) -> Option<(u32, u32)> {
        let bytes = self.asset_bytes(asset)?;
        crate::image_format::image_dimensions_from_bytes(bytes.as_ref())
    }

    /// Blank page after width, height, unit, resolution, and background wires.
    ///
    /// A wired unit converts an unwired edge so the authored pixel count stays.
    /// That count uses the stored resolution. A wired edge is already in the
    /// resolved unit. A wired resolution changes the bitmap only when the
    /// resolved unit is inches or centimeters. Pixels is derived and has no input.
    pub fn resolved_blank_params(&self, id: ObjectId) -> Option<NodeParams> {
        let params = match self.object_payload(id)? {
            Payload::Node(node) if matches!(node.params, NodeParams::Blank { .. }) => {
                node.params.clone()
            }
            _ => return None,
        };
        let mut stack = HashSet::new();
        self.resolve_blank(id, &params, &mut stack)
    }

    fn resolve_blank(
        &self,
        id: ObjectId,
        params: &NodeParams,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> Option<NodeParams> {
        let NodeParams::Blank {
            width,
            height,
            unit,
            ppi,
            background,
            r,
            g,
            b,
            gradient,
        } = params
        else {
            return None;
        };
        let (width, height, unit, ppi, background, r, g, b) =
            (*width, *height, *unit, *ppi, *background, *r, *g, *b);
        let gradient = gradient.clone();
        let stored_ppi = ppi;
        let ppi = self.wired_number(id, SocketKey::PPI, stack).unwrap_or(ppi);
        let unit_out = self
            .wired_text(id, SocketKey::UNIT, stack)
            .as_deref()
            .and_then(parse_blank_unit)
            .unwrap_or(unit);
        let width = match self.wired_number(id, SocketKey::WIDTH, stack) {
            Some(value) => value,
            None if unit_out != unit => {
                let pixels = unit.pixel_edge(width, stored_ppi) as f32;
                unit_out.from_pixels(pixels, ppi)
            }
            None => width,
        };
        let height = match self.wired_number(id, SocketKey::HEIGHT, stack) {
            Some(value) => value,
            None if unit_out != unit => {
                let pixels = unit.pixel_edge(height, stored_ppi) as f32;
                unit_out.from_pixels(pixels, ppi)
            }
            None => height,
        };
        let background = self
            .wired_text(id, SocketKey::BACKGROUND, stack)
            .as_deref()
            .and_then(parse_blank_background)
            .unwrap_or(background);
        let mut resolved = NodeParams::Blank {
            width,
            height,
            unit: unit_out,
            ppi,
            background,
            r,
            g,
            b,
            gradient,
        };
        resolved.sanitize();
        Some(resolved)
    }

    /// Noise parameters after number-socket overrides.
    ///
    /// Width and height in the returned params include a wired width or height.
    /// A wired image still decides the bitmap size.
    pub fn resolved_noise_params(&self, id: ObjectId) -> Option<NodeParams> {
        let params = match self.object_payload(id)? {
            Payload::Node(node) if matches!(node.params, NodeParams::Noise(_)) => node.params,
            _ => return None,
        };
        let mut stack = HashSet::new();
        self.resolve_noise(id, &params, &mut stack)
    }

    fn resolve_noise(
        &self,
        id: ObjectId,
        params: &NodeParams,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> Option<NodeParams> {
        let NodeParams::Noise(mut noise) = params.clone() else {
            return None;
        };
        for key in NoiseParams::NUMBER_SOCKETS {
            if let Some(value) = self.wired_number(id, key, stack) {
                noise.apply_number(key, f64::from(value));
            }
        }
        Some(NodeParams::Noise(noise.sanitized()))
    }

    fn blank_scalar_output(
        &self,
        id: ObjectId,
        stored: &NodeParams,
        socket: SocketKey,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> Option<ScalarValue> {
        let resolved = self.resolve_blank(id, stored, stack)?;
        let NodeParams::Blank {
            width,
            height,
            unit,
            ppi,
            background,
            ..
        } = resolved
        else {
            return None;
        };
        if socket == SocketKey::WIDTH {
            Some(ScalarValue::Number(width))
        } else if socket == SocketKey::HEIGHT {
            Some(ScalarValue::Number(height))
        } else if socket == SocketKey::UNIT {
            Some(ScalarValue::Text(unit.as_str().to_string()))
        } else if socket == SocketKey::PPI {
            Some(ScalarValue::Number(ppi))
        } else if socket == SocketKey::BACKGROUND {
            Some(ScalarValue::Text(background.as_str().to_string()))
        } else if socket == SocketKey::PIXELS {
            resolved
                .blank_pixel_size()
                .map(|(w, h)| ScalarValue::Vec2(w as f32, h as f32))
        } else {
            None
        }
    }

    fn wired_number(
        &self,
        id: ObjectId,
        socket: SocketKey,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> Option<f32> {
        let (from_object, from_socket) = self.effective_input(id, socket)?;
        self.eval_lightweight_inner(from_object, from_socket, stack)
            .and_then(|value| value.as_number())
            .filter(|value| value.is_finite())
    }

    /// Returns the connected [`crate::AsciiArtboard`] feeding a [`NodeKind::TextToImage`]
    /// node via either its dedicated `ARTBOARD` socket or its `TEXT` socket.
    pub fn connected_ascii_artboard_for_text_to_image(
        &self,
        id: ObjectId,
    ) -> Option<(ObjectId, crate::AsciiArtboard)> {
        for sock in [SocketKey::ARTBOARD, SocketKey::TEXT] {
            if let Some((src, _)) = self.effective_input(id, sock)
                && let Some(Payload::AsciiArtboard(ascii)) = self.object_payload(src)
            {
                return Some((src, ascii));
            }
        }
        None
    }

    /// Returns the connected [`NodeKind::ImageToAscii`] node feeding a [`NodeKind::TextToImage`]
    /// node via its `TEXT` socket when no [`crate::AsciiArtboard`] is connected.
    pub fn connected_image_to_ascii_for_text_to_image(
        &self,
        id: ObjectId,
    ) -> Option<(ObjectId, crate::AsciiImageOptions)> {
        if self.connected_ascii_artboard_for_text_to_image(id).is_some() {
            return None;
        }
        let (src, _) = self.effective_input(id, SocketKey::TEXT)?;
        if let Some(Payload::Node(node)) = self.object_payload(src)
            && let NodeParams::ImageToAscii(opts) = &node.params
        {
            return Some((src, opts.clone()));
        }
        None
    }

    fn resolve_image_to_ascii_opts(
        &self,
        id: ObjectId,
        stored: &crate::AsciiImageOptions,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> crate::AsciiImageOptions {
        let mut opts = stored.clone();
        if self.effective_input(id, SocketKey::WIDTH).is_some() {
            let v = self.eval_number_input(id, SocketKey::WIDTH, opts.width as f32, stack);
            opts.width = v
                .round()
                .clamp(4.0, crate::AsciiArtboard::MAX_GRID_DIM as f32) as usize;
        }
        if self.effective_input(id, SocketKey::BRIGHTNESS).is_some() {
            let v = self.eval_number_input(id, SocketKey::BRIGHTNESS, opts.brightness, stack);
            opts.brightness = v.clamp(-1.0, 1.0);
        }
        if self.effective_input(id, SocketKey::CONTRAST).is_some() {
            let v = self.eval_number_input(id, SocketKey::CONTRAST, opts.contrast, stack);
            opts.contrast = v.clamp(-1.0, 1.0);
        }
        if self.effective_input(id, SocketKey::THRESHOLD).is_some() {
            let v = self.eval_number_input(id, SocketKey::THRESHOLD, opts.threshold, stack);
            opts.threshold = v.clamp(0.0, 1.0);
        }
        opts
    }

    /// Resolves wired `TEXT`, `COLOR`, `BACKGROUND`, `SIZE`, and `WIDTH` inputs for a
    /// [`NodeKind::TextToImage`] node and sanitizes the result.
    pub fn resolve_text_to_image(
        &self,
        id: ObjectId,
        stored: &crate::TextToImageParams,
    ) -> crate::TextToImageParams {
        let mut stack = HashSet::new();
        self.resolve_text_to_image_inner(id, stored, &mut stack)
    }

    fn resolve_text_to_image_inner(
        &self,
        id: ObjectId,
        stored: &crate::TextToImageParams,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> crate::TextToImageParams {
        let mut out = stored.clone();
        if let Some(t) = self.wired_text(id, SocketKey::TEXT, stack) {
            out.text = t;
        }
        if let Some((src, sock)) = self.effective_input(id, SocketKey::COLOR)
            && let Some(c) = self.eval_color_output(src, sock)
        {
            out.color = [c.r, c.g, c.b, c.a];
        }
        if let Some((src, sock)) = self.effective_input(id, SocketKey::BACKGROUND)
            && let Some(c) = self.eval_color_output(src, sock)
        {
            out.bg_color = [c.r, c.g, c.b, c.a];
        }
        out.font_size = self.eval_number_input(id, SocketKey::SIZE, out.font_size, stack);
        if self.effective_input(id, SocketKey::WIDTH).is_some() {
            let width_f = self.eval_number_input(id, SocketKey::WIDTH, out.width as f32, stack);
            let rounded = width_f.round();
            out.width = if rounded <= 0.0 {
                0
            } else {
                rounded.clamp(
                    crate::MIN_TEXT_IMAGE_DIM as f32,
                    crate::MAX_TEXT_IMAGE_DIM as f32,
                ) as u32
            };
        }
        out.sanitize();
        out
    }

    fn wired_text(
        &self,
        id: ObjectId,
        socket: SocketKey,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> Option<String> {
        let (from_object, from_socket) = self.effective_input(id, socket)?;
        match self.eval_lightweight_inner(from_object, from_socket, stack)? {
            ScalarValue::Text(text) => Some(text),
            _ => None,
        }
    }

    fn text_to_image_resolved_dims(
        &self,
        id: ObjectId,
        stored: &crate::TextToImageParams,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> Option<(u32, u32)> {
        let resolved = self.resolve_text_to_image_inner(id, stored, stack);
        let target_w = (resolved.width >= crate::MIN_TEXT_IMAGE_DIM).then_some(resolved.width);
        if let Some((_, ascii)) = self.connected_ascii_artboard_for_text_to_image(id) {
            Some(crate::ascii_artboard_image_dims(
                &ascii,
                resolved.padding,
                target_w,
            ))
        } else if let Some((ascii_id, opts)) = self.connected_image_to_ascii_for_text_to_image(id) {
            let resolved_opts = self.resolve_image_to_ascii_opts(ascii_id, &opts, stack);
            let (iw, ih) = self.eval_wired_image_full_dims(ascii_id, SocketKey::IMAGE, stack)?;
            let (gw, gh) = crate::compute_ascii_image_dims(iw, ih, &resolved_opts);
            Some(crate::ascii_grid_image_dims(
                gw,
                gh,
                crate::AsciiArtboard::DEFAULT_CELL_W,
                crate::AsciiArtboard::DEFAULT_CELL_H,
                resolved.padding,
                target_w,
            ))
        } else {
            Some(resolved.estimated_dims())
        }
    }

    fn eval_image_full_dims(
        &self,
        id: ObjectId,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> Option<(u32, u32)> {
        if !stack.insert((id, SocketKey::IMAGE)) {
            return None;
        }
        let result = (|| {
            let payload = self.object_payload(id)?;
            match &payload {
                Payload::Image(img) => self.asset_pixel_size(img.asset),
                Payload::Node(node) => match &node.params {
                    NodeParams::ImageInput { source } => self.image_input_pixel_size(source),
                    NodeParams::Blank { .. } => self
                        .resolve_blank(id, &node.params, stack)?
                        .blank_pixel_size(),
                    NodeParams::Rasterize { scale } => self.rasterize_output_size(id, *scale),
                    NodeParams::TextToImage(stored) => {
                        self.text_to_image_resolved_dims(id, stored, stack)
                    }
                    NodeParams::Color { .. } => Some((512, 512)),
                    NodeParams::IfElse {
                        data_type: crate::SocketType::Image,
                        condition,
                        ..
                    } => {
                        let cond = self.eval_if_else_condition(id, *condition);
                        let branch = if cond {
                            SocketKey::TRUE
                        } else {
                            SocketKey::FALSE
                        };
                        self.eval_wired_image_full_dims(id, branch, stack)
                    }
                    NodeParams::ColorRamp(_) => self
                        .eval_wired_image_full_dims(id, SocketKey::FACTOR, stack)
                        .or(Some((512, 512))),
                    NodeParams::Math { .. } => [SocketKey::A, SocketKey::B, SocketKey::C]
                        .into_iter()
                        .find_map(|key| self.eval_wired_image_full_dims(id, key, stack))
                        .or(Some((64, 64))),
                    NodeParams::VectorMath { .. } => [
                        SocketKey::VECTOR_A,
                        SocketKey::VECTOR_B,
                        SocketKey::VECTOR_C,
                        SocketKey::SCALE,
                    ]
                    .into_iter()
                    .find_map(|key| self.eval_wired_image_full_dims(id, key, stack))
                    .or(Some((64, 64))),
                    NodeParams::MapRange { .. } => [
                        SocketKey::VALUE,
                        SocketKey::FROM_MIN,
                        SocketKey::FROM_MAX,
                        SocketKey::TO_MIN,
                        SocketKey::TO_MAX,
                        SocketKey::STEPS,
                    ]
                    .into_iter()
                    .find_map(|key| self.eval_wired_image_full_dims(id, key, stack))
                    .or(Some((64, 64))),
                    NodeParams::Clamp { .. } => [SocketKey::VALUE, SocketKey::MIN, SocketKey::MAX]
                        .into_iter()
                        .find_map(|key| self.eval_wired_image_full_dims(id, key, stack))
                        .or(Some((64, 64))),
                    NodeParams::ResizeImage {
                        fit,
                        width,
                        height,
                        scale,
                        long_edge,
                        ..
                    } => {
                        let (base_w, base_h) =
                            self.eval_wired_image_full_dims(id, SocketKey::IMAGE, stack)?;
                        let (size_w, size_h) = match fit {
                            ResizeFit::Pixels => (
                                clamp_pixel_dim(self.eval_number_input(
                                    id,
                                    SocketKey::OUT_W,
                                    *width as f32,
                                    stack,
                                )),
                                clamp_pixel_dim(self.eval_number_input(
                                    id,
                                    SocketKey::OUT_H,
                                    *height as f32,
                                    stack,
                                )),
                            ),
                            ResizeFit::Scale | ResizeFit::LongEdge => (base_w, base_h),
                        };
                        Some(fit.output_size(size_w, size_h, *scale, *long_edge, base_w, base_h))
                    }
                    NodeParams::Transform {
                        x,
                        y,
                        rotation,
                        scale,
                    } => {
                        let (src_w, src_h) =
                            self.eval_wired_image_full_dims(id, SocketKey::IMAGE, stack)?;
                        let x_val = self.eval_number_input(id, SocketKey::X, *x, stack);
                        let y_val = self.eval_number_input(id, SocketKey::Y, *y, stack);
                        let rot_val =
                            self.eval_number_input(id, SocketKey::ROTATION, *rotation, stack);
                        let scale_val = self.eval_number_input(id, SocketKey::SCALE, *scale, stack);
                        Some(full_transform_canvas_size(
                            src_w, src_h, x_val, y_val, rot_val, scale_val,
                        ))
                    }
                    NodeParams::Tile {
                        size_mode,
                        columns,
                        rows,
                        ..
                    } => {
                        let (src_w, src_h) =
                            self.eval_wired_image_full_dims(id, SocketKey::IMAGE, stack)?;
                        let cols = tile_count_from_number(self.eval_number_input(
                            id,
                            SocketKey::COLUMNS,
                            *columns as f32,
                            stack,
                        ));
                        let rows_val = tile_count_from_number(self.eval_number_input(
                            id,
                            SocketKey::ROWS,
                            *rows as f32,
                            stack,
                        ));
                        tile_output_size(src_w, src_h, cols, rows_val, *size_mode).ok()
                    }
                    NodeParams::Mix { .. } => self
                        .eval_wired_image_full_dims(id, SocketKey::IMAGE_A, stack)
                        .or_else(|| self.eval_wired_image_full_dims(id, SocketKey::IMAGE_B, stack)),
                    NodeParams::BlendingEffect { layers } => {
                        let is_fill_layer = |idx: usize| -> bool {
                            let Some((src, _)) =
                                self.effective_input(id, SocketKey::BLEND_LAYER_IMAGES[idx])
                            else {
                                return false;
                            };
                            match self.object_payload(src) {
                                Some(Payload::Node(n)) => match &n.params {
                                    NodeParams::Color { .. } => true,
                                    NodeParams::ColorRamp(_) => self
                                        .effective_input(src, SocketKey::FACTOR)
                                        .and_then(|(fs, fs_sock)| {
                                            self.get_socket(fs, fs_sock, SocketDir::Out)
                                        })
                                        .is_none_or(|d| d.ty != crate::SocketType::Image),
                                    _ => false,
                                },
                                _ => false,
                            }
                        };
                        let visible: Vec<usize> = layers
                            .iter()
                            .take(MAX_BLEND_LAYERS)
                            .enumerate()
                            .filter(|(_, layer)| layer.visible)
                            .map(|(idx, _)| idx)
                            .collect();
                        visible
                            .iter()
                            .copied()
                            .filter(|&idx| !is_fill_layer(idx))
                            .find_map(|idx| {
                                self.eval_wired_image_full_dims(
                                    id,
                                    SocketKey::BLEND_LAYER_IMAGES[idx],
                                    stack,
                                )
                            })
                            .or_else(|| {
                                visible.into_iter().find_map(|idx| {
                                    self.eval_wired_image_full_dims(
                                        id,
                                        SocketKey::BLEND_LAYER_IMAGES[idx],
                                        stack,
                                    )
                                })
                            })
                    }
                    NodeParams::Channels {
                        mode: ChannelMode::Combine,
                        custom_channels,
                    } => {
                        let base_keys = [
                            SocketKey::RGB,
                            SocketKey::R,
                            SocketKey::G,
                            SocketKey::BL,
                            SocketKey::ALPHA,
                        ];
                        for key in base_keys {
                            if let Some(dims) = self.eval_wired_image_full_dims(id, key, stack) {
                                return Some(dims);
                            }
                        }
                        let extra = custom_channels.len().min(MAX_CUSTOM_CHANNELS);
                        for key in &SocketKey::CUSTOM_CHANNELS[..extra] {
                            if let Some(dims) = self.eval_wired_image_full_dims(id, *key, stack) {
                                return Some(dims);
                            }
                        }
                        None
                    }
                    NodeParams::Noise(_) => {
                        if self.effective_input(id, SocketKey::IMAGE).is_some() {
                            self.eval_wired_image_full_dims(id, SocketKey::IMAGE, stack)
                        } else {
                            let resolved = self.resolve_noise(id, &node.params, stack)?;
                            let NodeParams::Noise(noise) = resolved else {
                                return None;
                            };
                            Some((noise.width, noise.height))
                        }
                    }
                    NodeParams::Reroute => {
                        self.eval_wired_image_full_dims(id, SocketKey::INPUT, stack)
                    }
                    NodeParams::CropStraighten(p) => {
                        let (w, h) = self.eval_wired_image_full_dims(id, SocketKey::IMAGE, stack)?;
                        Some(p.output_dims(w, h))
                    }
                    NodeParams::PhotoMask(_) => {
                        if self.effective_input(id, SocketKey::IMAGE).is_some() {
                            self.eval_wired_image_full_dims(id, SocketKey::IMAGE, stack)
                        } else {
                            None
                        }
                    }
                    NodeParams::ImageOutput(_)
                    | NodeParams::ImageToAscii(_)
                    | NodeParams::Invert { .. }
                    | NodeParams::Levels { .. }
                    | NodeParams::Hsl { .. }
                    | NodeParams::Threshold { .. }
                    | NodeParams::ChromaKey { .. }
                    | NodeParams::Filters { .. }
                    | NodeParams::DepthOfField { .. }
                    | NodeParams::Light(_)
                    | NodeParams::WhiteBalance(_)
                    | NodeParams::Presence(_)
                    | NodeParams::Vignette(_)
                    | NodeParams::FilmGrain(_)
                    | NodeParams::Glow(_)
                    | NodeParams::ToneCurve(_)
                    | NodeParams::ColorMixer(_)
                    | NodeParams::ColorGrading(_)
                    | NodeParams::Sharpen(_)
                    | NodeParams::Denoise(_)
                    | NodeParams::Lut3d(_)
                    | NodeParams::LensCorrection(_)
                    | NodeParams::Offset(_)
                    | NodeParams::BlackAndWhite(_)
                    | NodeParams::ColorCalibration(_)
                    | NodeParams::Scopes(_)
                    | NodeParams::Channels {
                        mode: ChannelMode::Separate,
                        ..
                    }
                    | NodeParams::Custom(_) => {
                        self.eval_wired_image_full_dims(id, SocketKey::IMAGE, stack)
                    }
                    _ => None,
                },
                _ => None,
            }
        })();
        stack.remove(&(id, SocketKey::IMAGE));
        result
    }

    fn rasterize_output_size(&self, id: ObjectId, scale: f32) -> Option<(u32, u32)> {
        let bounds = self.rasterize_source_bounds(id)?;
        Some(crate::raster_pixel_size(bounds, scale))
    }

    /// World bounds of the source Rasterize will bake.
    ///
    /// A connected Path wins over Object. A Create Outline path uses the text
    /// box that feeds it, so width and height match the baked bitmap.
    pub fn rasterize_source_bounds(&self, id: ObjectId) -> Option<crate::Aabb> {
        if let Some((source, _)) = self.effective_input(id, SocketKey::PATH) {
            return self.rasterize_path_source_bounds(source);
        }
        let (source, _) = self.effective_input(id, SocketKey::OBJECT)?;
        self.object_raster_bounds(source)
    }

    pub fn rasterize_path_source_bounds(&self, source_id: ObjectId) -> Option<crate::Aabb> {
        match self.object_payload(source_id)? {
            Payload::Node(node) if matches!(node.params, NodeParams::CreateOutline { .. }) => {
                self.outline_text_bounds(source_id)
            }
            Payload::Node(node) if matches!(node.params, NodeParams::FillStroke { .. }) => {
                let (from_object, _) = self.effective_input(source_id, SocketKey::PATH)?;
                match self.object_payload(from_object)? {
                    Payload::Path(path) => Some(Self::bounds_at_origin(path.tight_bounds())),
                    _ => self.rasterize_path_source_bounds(from_object),
                }
            }
            _ => self.object_raster_bounds(source_id),
        }
    }

    fn outline_text_bounds(&self, outline_id: ObjectId) -> Option<crate::Aabb> {
        let (src_id, text) = self.connected_text_source(outline_id)?;
        if matches!(self.object_payload(src_id), Some(Payload::Text(_))) {
            return self.object_raster_bounds(src_id);
        }
        Some(crate::Aabb {
            min: crate::math::Vec2::ZERO,
            max: crate::math::Vec2::new(text.width.max(1.0), text.height.max(1.0)),
        })
    }

    fn bounds_at_origin(bounds: crate::Aabb) -> crate::Aabb {
        let width = (bounds.max.x - bounds.min.x).max(1.0);
        let height = (bounds.max.y - bounds.min.y).max(1.0);
        crate::Aabb {
            min: crate::math::Vec2::ZERO,
            max: crate::math::Vec2::new(width, height),
        }
    }

    fn eval_wired_image_full_dims(
        &self,
        id: ObjectId,
        socket: SocketKey,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> Option<(u32, u32)> {
        let (from_object, _) = self.effective_input(id, socket)?;
        self.eval_image_full_dims(from_object, stack)
    }

    fn eval_number_input(
        &self,
        id: ObjectId,
        socket: SocketKey,
        fallback: f32,
        stack: &mut HashSet<(ObjectId, SocketKey)>,
    ) -> f32 {
        let Some((from_object, from_socket)) = self.effective_input(id, socket) else {
            return fallback;
        };
        self.eval_lightweight_inner(from_object, from_socket, stack)
            .and_then(|v| v.as_number())
            .unwrap_or(fallback)
    }

    pub(crate) fn restore_connection(&mut self, id: ConnectionId, connection: Connection) -> bool {
        self.connections.restore(id, connection)
    }

    pub(crate) fn connections_touching(
        &self,
        ids: &HashSet<ObjectId>,
    ) -> Vec<(ConnectionId, Connection)> {
        let mut found: Vec<_> = self
            .connections
            .iter()
            .filter(|(_, connection)| {
                ids.contains(&connection.from_object) || ids.contains(&connection.to_object)
            })
            .map(|(id, connection)| (id, *connection))
            .collect();
        found.sort_by_key(|(id, _)| (id.index(), id.generation()));
        found
    }

    pub(in crate::data) fn detach_connections(&mut self, id: ObjectId) {
        let doomed: Vec<ConnectionId> = self
            .connections
            .iter()
            .filter(|(_, connection)| connection.from_object == id || connection.to_object == id)
            .map(|(connection_id, _)| connection_id)
            .collect();
        for connection_id in doomed {
            self.connections.remove(connection_id);
        }
    }

    fn leave_rejection(
        &self,
        from_object: ObjectId,
        from_socket: SocketKey,
        to_object: ObjectId,
        to_socket: SocketKey,
    ) -> DocumentError {
        let Some(_from_def) = self.get_socket(from_object, from_socket, SocketDir::Out) else {
            return DocumentError::UnknownSocket;
        };
        let Some(to_def) = self.get_socket(to_object, to_socket, SocketDir::In) else {
            return DocumentError::UnknownSocket;
        };
        if !self.sockets_compatible_for_link(from_object, from_socket, to_object, to_socket) {
            return DocumentError::IncompatibleSockets;
        }
        if !to_def.multi && self.is_driven(to_object, to_socket) {
            return DocumentError::InputOccupied;
        }
        if self.reaches(to_object, from_object) {
            return DocumentError::ConnectionCycle;
        }
        DocumentError::UnknownSocket
    }

    fn prepare_connection(&self, connection: &Connection) -> Result<(), DocumentError> {
        if self.object_payload(connection.from_object).is_none() {
            return Err(DocumentError::MissingObject(connection.from_object));
        }
        if self.object_payload(connection.to_object).is_none() {
            return Err(DocumentError::MissingObject(connection.to_object));
        }
        let _from_def = self
            .get_socket(
                connection.from_object,
                connection.from_socket,
                SocketDir::Out,
            )
            .ok_or(DocumentError::UnknownSocket)?;
        let to_def = self
            .get_socket(connection.to_object, connection.to_socket, SocketDir::In)
            .ok_or(DocumentError::UnknownSocket)?;
        if !self.sockets_compatible_for_link(
            connection.from_object,
            connection.from_socket,
            connection.to_object,
            connection.to_socket,
        ) {
            return Err(DocumentError::IncompatibleSockets);
        }
        if !to_def.multi && self.is_driven(connection.to_object, connection.to_socket) {
            return Err(DocumentError::InputOccupied);
        }
        if self.reaches(connection.to_object, connection.from_object) {
            return Err(DocumentError::ConnectionCycle);
        }
        Ok(())
    }

    /// True when following wires from `start` reaches `target`, including `start == target`.
    pub(crate) fn reaches(&self, start: ObjectId, target: ObjectId) -> bool {
        let mut pending = vec![start];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if id == target {
                return true;
            }
            for target in self.flow_targets(id) {
                pending.push(target);
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

use crate::data::node_payload::{
        MathOp, NodeKind, NodeParams, NodePayload, ResizeFilter, ResizeFit,
    };
    use crate::data::noise::NoiseParams;
    use crate::data::nodes::node_socket_defs;
    use crate::data::nodes::{SocketDir, SocketType, socket_defs};
    use crate::data::payload::VectorPath;
    use crate::math::Transform2D;
    use image::ImageEncoder;

    fn image(doc: &mut Document, name: &str, bytes: &[u8]) -> ObjectId {
        doc.add_image(name, 128.0, 64.0, bytes, Transform2D::IDENTITY, None)
            .unwrap()
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                &[9, 8, 7, 255].repeat((width as usize) * (height as usize)),
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )
            .expect("encode png");
        bytes
    }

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
    fn image_object_exposes_rgba_input_and_metadata_outputs() {
        let mut doc = Document::new();
        let photo = doc
            .add_image(
                "hero.png",
                128.0,
                64.0,
                &png(7, 9),
                Transform2D {
                    scale: crate::math::Vec2::new(3.0, 4.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let defs = socket_defs(&doc.object_payload(photo).unwrap());
        assert_eq!(defs.iter().filter(|d| d.dir == SocketDir::In).count(), 1);
        assert_eq!(defs.iter().filter(|d| d.dir == SocketDir::Out).count(), 5);
        assert_eq!(
            doc.get_socket(photo, SocketKey::OBJECT, SocketDir::Out)
                .map(|d| d.ty),
            Some(SocketType::Object)
        );
        assert_eq!(
            doc.get_socket(photo, SocketKey::IMAGE, SocketDir::In)
                .map(|d| d.ty),
            Some(SocketType::Image)
        );
        assert_eq!(
            doc.get_socket(photo, SocketKey::IMAGE, SocketDir::Out)
                .map(|d| d.ty),
            Some(SocketType::Image)
        );
        assert_eq!(
            doc.get_socket(photo, SocketKey::WIDTH, SocketDir::Out)
                .map(|d| d.ty),
            Some(SocketType::Number)
        );
        assert_eq!(
            doc.get_socket(photo, SocketKey::HEIGHT, SocketDir::Out)
                .map(|d| d.ty),
            Some(SocketType::Number)
        );
        assert_eq!(
            doc.get_socket(photo, SocketKey::NAME, SocketDir::Out)
                .map(|d| d.ty),
            Some(SocketType::Text)
        );
        assert_eq!(
            doc.eval_lightweight_output(photo, SocketKey::WIDTH),
            Some(ScalarValue::Number(7.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(photo, SocketKey::HEIGHT),
            Some(ScalarValue::Number(9.0))
        );
        assert_eq!(doc.image_pixel_size(photo), Some((7, 9)));
        assert_eq!(
            doc.eval_lightweight_output(photo, SocketKey::NAME),
            Some(ScalarValue::Text("hero.png".to_string()))
        );
    }

    #[test]
    fn image_output_size_follows_new_w_and_the_image_for_scale() {
        let mut doc = Document::new();
        let photo = image(&mut doc, "src", &png(10, 4));
        let resize = doc
            .add_node(
                "Resize",
                NodePayload::from_params(
                    NodeParams::ResizeImage {
                        filter: ResizeFilter::Nearest,
                        fit: ResizeFit::Pixels,
                        width: 2,
                        height: 2,
                        scale: 100.0,
                        long_edge: 1920,
                        lock_ratio: false,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = node(&mut doc, NodeKind::ImageOutput);
        let new_w = doc
            .add_node(
                "nw",
                NodePayload::from_params(NodeParams::Value { value: 6.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let new_h = doc
            .add_node(
                "nh",
                NodePayload::from_params(NodeParams::Value { value: 3.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(photo, SocketKey::IMAGE, resize, SocketKey::IMAGE)
            .unwrap();
        doc.connect(new_w, SocketKey::VALUE, resize, SocketKey::OUT_W)
            .unwrap();
        doc.connect(new_h, SocketKey::VALUE, resize, SocketKey::OUT_H)
            .unwrap();
        doc.connect(resize, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(out, SocketKey::WIDTH),
            Some(ScalarValue::Number(6.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(out, SocketKey::HEIGHT),
            Some(ScalarValue::Number(3.0))
        );

        let Payload::Node(mut node) = doc.object_payload(resize).unwrap() else {
            panic!("resize");
        };
        node.params = NodeParams::ResizeImage {
            filter: ResizeFilter::Nearest,
            fit: ResizeFit::Scale,
            width: 2,
            height: 2,
            scale: 100.0,
            long_edge: 1920,
            lock_ratio: false,
        };
        doc.replace_payload(resize, Payload::Node(node));
        assert_eq!(
            doc.eval_lightweight_output(out, SocketKey::WIDTH),
            Some(ScalarValue::Number(10.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(out, SocketKey::HEIGHT),
            Some(ScalarValue::Number(4.0))
        );
        assert_eq!(
            doc.wired_image_pixel_size(resize, SocketKey::IMAGE),
            Some((10, 4))
        );
    }

    #[test]
    fn noise_sockets_and_driven_numbers_follow_the_spec() {
        let defs = node_socket_defs(&NodeParams::default_for(NodeKind::Noise));
        let keys: Vec<_> = defs
            .iter()
            .map(|def| (def.key.as_str(), def.ty, def.dir))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("image", SocketType::Image, SocketDir::In),
                ("width", SocketType::Number, SocketDir::In),
                ("height", SocketType::Number, SocketDir::In),
                ("scale", SocketType::Number, SocketDir::In),
                ("seed", SocketType::Number, SocketDir::In),
                ("z", SocketType::Number, SocketDir::In),
                ("octaves", SocketType::Number, SocketDir::In),
                ("persistence", SocketType::Number, SocketDir::In),
                ("lacunarity", SocketType::Number, SocketDir::In),
                ("warp_strength", SocketType::Number, SocketDir::In),
                ("contrast", SocketType::Number, SocketDir::In),
                ("brightness", SocketType::Number, SocketDir::In),
                ("image", SocketType::Image, SocketDir::Out),
            ]
        );

        let mut doc = Document::new();
        let noise = node(&mut doc, NodeKind::Noise);
        let Payload::Node(mut stored) = doc.object_payload(noise).unwrap() else {
            panic!("noise");
        };
        let NodeParams::Noise(ref mut params) = stored.params else {
            panic!("noise params");
        };
        params.width = 64;
        params.height = 32;
        params.seed = 1;
        doc.replace_payload(noise, Payload::Node(stored));

        let width_src = node(&mut doc, NodeKind::Value);
        let Payload::Node(mut width_node) = doc.object_payload(width_src).unwrap() else {
            panic!("value");
        };
        width_node.params = NodeParams::Value { value: 100.4 };
        doc.replace_payload(width_src, Payload::Node(width_node));
        doc.connect(width_src, SocketKey::VALUE, noise, SocketKey::WIDTH)
            .unwrap();

        let seed_src = node(&mut doc, NodeKind::Value);
        let Payload::Node(mut seed_node) = doc.object_payload(seed_src).unwrap() else {
            panic!("value");
        };
        seed_node.params = NodeParams::Value { value: 7.6 };
        doc.replace_payload(seed_src, Payload::Node(seed_node));
        doc.connect(seed_src, SocketKey::VALUE, noise, SocketKey::SEED)
            .unwrap();

        let NodeParams::Noise(resolved) = doc.resolved_noise_params(noise).unwrap() else {
            panic!("resolved noise");
        };
        assert_eq!(resolved.width, 100);
        assert_eq!(resolved.height, 32);
        assert_eq!(resolved.seed, 8);
        assert_eq!(resolved.scale, NoiseParams::default().scale);

        let Payload::Node(still_stored) = doc.object_payload(noise).unwrap() else {
            panic!("stored");
        };
        let NodeParams::Noise(stored_params) = still_stored.params else {
            panic!("stored noise");
        };
        assert_eq!(stored_params.width, 64);
        assert_eq!(stored_params.seed, 1);

        let mut stack = HashSet::new();
        assert_eq!(doc.eval_image_full_dims(noise, &mut stack), Some((100, 32)));

        let page = node(&mut doc, NodeKind::Blank);
        doc.connect(page, SocketKey::IMAGE, noise, SocketKey::IMAGE)
            .unwrap();
        let mut stack = HashSet::new();
        assert_eq!(
            doc.eval_image_full_dims(noise, &mut stack),
            Some((1920, 1080))
        );
        let NodeParams::Noise(with_image) = doc.resolved_noise_params(noise).unwrap() else {
            panic!("resolved");
        };
        assert_eq!(with_image.width, 100);
    }

    #[test]
    fn depth_of_field_accepts_image_on_depth_and_number_on_focus() {
        let mut doc = Document::new();
        let source = node(&mut doc, NodeKind::ImageOutput);
        let dof = node(&mut doc, NodeKind::DepthOfField);
        let value = node(&mut doc, NodeKind::Value);

        doc.connect(source, SocketKey::IMAGE, dof, SocketKey::DEPTH)
            .unwrap();
        doc.connect(value, SocketKey::VALUE, dof, SocketKey::FOCUS)
            .unwrap();
        assert_eq!(
            doc.connect(source, SocketKey::IMAGE, dof, SocketKey::FOCUS),
            Err(DocumentError::IncompatibleSockets)
        );
    }

    #[test]
    fn image_can_drive_mix_factor_and_blend_opacity() {
        let mut doc = Document::new();
        let photo = image(&mut doc, "mask", b"mask");
        let mix = node(&mut doc, NodeKind::Mix);
        let blend = node(&mut doc, NodeKind::BlendingEffect);
        let invert = node(&mut doc, NodeKind::Invert);
        let value = node(&mut doc, NodeKind::Value);

        doc.connect(photo, SocketKey::IMAGE, mix, SocketKey::FACTOR)
            .unwrap();
        doc.connect(photo, SocketKey::IMAGE, blend, SocketKey::OPACITY)
            .unwrap();
        assert_eq!(
            doc.connect(photo, SocketKey::IMAGE, invert, SocketKey::AMOUNT),
            Err(DocumentError::IncompatibleSockets)
        );
        assert_eq!(
            doc.connect(value, SocketKey::VALUE, mix, SocketKey::FACTOR),
            Err(DocumentError::InputOccupied)
        );
        let (factor_wire, _) = doc.connection_to_input(mix, SocketKey::FACTOR).unwrap();
        assert!(doc.disconnect(factor_wire));
        doc.connect(value, SocketKey::VALUE, mix, SocketKey::FACTOR)
            .unwrap();

        let blend_inputs: Vec<_> = doc
            .compatible_inputs(photo, SocketKey::IMAGE, blend)
            .into_iter()
            .map(|def| def.key)
            .collect();
        assert!(blend_inputs.contains(&SocketKey::IMAGE_A));
        assert!(blend_inputs.contains(&SocketKey::OPACITY));
        assert!(
            !doc.compatible_inputs(photo, SocketKey::IMAGE, invert)
                .iter()
                .any(|def| def.key == SocketKey::AMOUNT)
        );
        let factor_sources: Vec<_> = doc
            .compatible_outputs(mix, SocketKey::FACTOR, photo)
            .into_iter()
            .map(|def| def.key)
            .collect();
        assert!(factor_sources.contains(&SocketKey::IMAGE));
        assert!(factor_sources.contains(&SocketKey::WIDTH));
        assert!(!factor_sources.contains(&SocketKey::NAME));
    }

    #[test]
    fn node_chain_validates_types_cycles_and_topological_order() {
        let mut doc = Document::new();
        let rect = doc
            .add_path(
                "box",
                VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let img = image(&mut doc, "a", b"a");
        let inv1 = node(&mut doc, NodeKind::Invert);
        let inv2 = node(&mut doc, NodeKind::Invert);
        let out = node(&mut doc, NodeKind::ImageOutput);

        assert_eq!(
            doc.connect(rect, SocketKey::WIDTH, out, SocketKey::IMAGE),
            Err(DocumentError::IncompatibleSockets)
        );
        assert_eq!(
            doc.connect(img, SocketKey::IMAGE, img, SocketKey::IMAGE),
            Err(DocumentError::ConnectionCycle)
        );
        assert_eq!(
            doc.connect(img, SocketKey::WIDTH, img, SocketKey::WIDTH),
            Err(DocumentError::UnknownSocket)
        );

        doc.connect(img, SocketKey::IMAGE, inv1, SocketKey::IMAGE)
            .unwrap();
        assert_eq!(
            doc.connect(img, SocketKey::IMAGE, inv1, SocketKey::IMAGE),
            Err(DocumentError::InputOccupied)
        );
        doc.connect(inv1, SocketKey::IMAGE, inv2, SocketKey::IMAGE)
            .unwrap();
        doc.connect(inv2, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();
        assert_eq!(
            doc.connect(inv1, SocketKey::IMAGE, inv1, SocketKey::IMAGE),
            Err(DocumentError::InputOccupied)
        );
        // Disconnect img -> inv1 to verify cycle detection directly.
        let img_wire = doc.connection_to_input(inv1, SocketKey::IMAGE).unwrap().0;
        assert!(doc.disconnect(img_wire));
        assert_eq!(
            doc.connect(inv2, SocketKey::IMAGE, inv1, SocketKey::IMAGE),
            Err(DocumentError::ConnectionCycle)
        );
        doc.connect(img, SocketKey::IMAGE, inv1, SocketKey::IMAGE)
            .unwrap();

        assert_eq!(doc.upstream_subgraph(out), vec![img, inv1, inv2, out]);
        assert_eq!(doc.downstream_sinks(img), vec![out]);
    }

    #[test]
    fn lightweight_value_and_math_evaluate_synchronously() {
        let mut doc = Document::new();
        let img = image(&mut doc, "photo", &png(8, 2));
        let val = doc
            .add_node(
                "val",
                NodePayload::from_params(NodeParams::Value { value: 2.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let math = doc
            .add_node(
                "math",
                NodePayload::from_params(
                    NodeParams::Math {
                        op: MathOp::Div,
                        a: 0.0,
                        b: 0.0,
                        c: 0.0,
                        clamp: false,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(img, SocketKey::WIDTH, math, SocketKey::A)
            .unwrap();
        doc.connect(val, SocketKey::VALUE, math, SocketKey::B)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(math, SocketKey::RESULT),
            Some(ScalarValue::Number(4.0))
        );
    }

    #[test]
    fn scalar_nodes_pass_wires_and_image_input_reports_pixels() {
use crate::data::bool_nodes::LogicOp;
use crate::data::node_payload::{ImageInputSource, VectorXyMode};

        let mut doc = Document::new();
        let vx = doc
            .add_node(
                "x",
                NodePayload::from_params(NodeParams::Value { value: 1.5 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let vy = doc
            .add_node(
                "y",
                NodePayload::from_params(NodeParams::Value { value: 2.5 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let combine = doc
            .add_node(
                "combine",
                NodePayload::from_params(
                    NodeParams::VectorXy {
                        mode: VectorXyMode::Combine,
                        x: 0.0,
                        y: 0.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let separate = doc
            .add_node(
                "separate",
                NodePayload::from_params(
                    NodeParams::VectorXy {
                        mode: VectorXyMode::Separate,
                        x: 9.0,
                        y: 9.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(vx, SocketKey::VALUE, combine, SocketKey::X)
            .unwrap();
        doc.connect(vy, SocketKey::VALUE, combine, SocketKey::Y)
            .unwrap();
        doc.connect(combine, SocketKey::VECTOR, separate, SocketKey::VECTOR)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(combine, SocketKey::VECTOR),
            Some(ScalarValue::Vec2(1.5, 2.5))
        );
        assert_eq!(
            doc.eval_lightweight_output(separate, SocketKey::X),
            Some(ScalarValue::Number(1.5))
        );
        assert_eq!(
            doc.eval_lightweight_output(separate, SocketKey::Y),
            Some(ScalarValue::Number(2.5))
        );

        let a = doc
            .add_node(
                "a",
                NodePayload::from_params(NodeParams::Value { value: 2.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let b = doc
            .add_node(
                "b",
                NodePayload::from_params(NodeParams::Value { value: 5.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sum = node(&mut doc, NodeKind::Sum);
        doc.connect(a, SocketKey::VALUE, sum, SocketKey::VALUES)
            .unwrap();
        doc.connect(b, SocketKey::VALUE, sum, SocketKey::VALUES)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(sum, SocketKey::SUM),
            Some(ScalarValue::Number(7.0))
        );

        let logic = doc
            .add_node(
                "logic",
                NodePayload::from_params(
                    NodeParams::Logic {
                        op: LogicOp::Or,
                        a: true,
                        b: false,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(logic, SocketKey::RESULT),
            Some(ScalarValue::Bool(true))
        );

        let output = node(&mut doc, NodeKind::Output);
        doc.connect(a, SocketKey::VALUE, output, SocketKey::INPUT)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(output, SocketKey::INPUT),
            Some(ScalarValue::Number(2.0))
        );

        let dir = std::env::temp_dir().join(format!("duckx-node-dim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tiny.png");
        image::RgbaImage::from_pixel(3, 5, image::Rgba([9, 8, 7, 255]))
            .save(&path)
            .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let photo = doc
            .add_image("photo", 128.0, 64.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let from_canvas = doc
            .add_node(
                "in-canvas",
                NodePayload::from_params(
                    NodeParams::ImageInput {
                        source: ImageInputSource::format_canvas(photo.index(), photo.generation()),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let from_file = doc
            .add_node(
                "in-file",
                NodePayload::from_params(
                    NodeParams::ImageInput {
                        source: path.display().to_string(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let empty_in = node(&mut doc, NodeKind::ImageInput);
        let defs = doc.object_sockets(empty_in);
        assert_eq!(defs.iter().filter(|d| d.dir == SocketDir::In).count(), 0);
        assert_eq!(defs.iter().filter(|d| d.dir == SocketDir::Out).count(), 4);
        assert_eq!(
            doc.get_socket(empty_in, SocketKey::IMAGE, SocketDir::Out)
                .map(|d| d.ty),
            Some(SocketType::Image)
        );
        assert_eq!(
            doc.get_socket(empty_in, SocketKey::WIDTH, SocketDir::Out)
                .map(|d| d.ty),
            Some(SocketType::Number)
        );
        assert_eq!(
            doc.get_socket(empty_in, SocketKey::HEIGHT, SocketDir::Out)
                .map(|d| d.ty),
            Some(SocketType::Number)
        );
        assert_eq!(
            doc.get_socket(empty_in, SocketKey::NAME, SocketDir::Out)
                .map(|d| d.ty),
            Some(SocketType::Text)
        );
        assert!(
            doc.get_socket(empty_in, SocketKey::VECTOR, SocketDir::Out)
                .is_none()
        );
        assert_eq!(doc.eval_lightweight_output(empty_in, SocketKey::WIDTH), None);
        assert_eq!(
            doc.eval_lightweight_output(empty_in, SocketKey::HEIGHT),
            None
        );
        assert_eq!(doc.eval_lightweight_output(empty_in, SocketKey::NAME), None);

        assert_eq!(
            doc.eval_lightweight_output(from_canvas, SocketKey::WIDTH),
            Some(ScalarValue::Number(3.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(from_canvas, SocketKey::HEIGHT),
            Some(ScalarValue::Number(5.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(from_canvas, SocketKey::NAME),
            Some(ScalarValue::Text("photo".to_string()))
        );
        assert_eq!(
            doc.eval_lightweight_output(from_canvas, SocketKey::VECTOR),
            None
        );

        assert_eq!(
            doc.eval_lightweight_output(from_file, SocketKey::WIDTH),
            Some(ScalarValue::Number(3.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(from_file, SocketKey::HEIGHT),
            Some(ScalarValue::Number(5.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(from_file, SocketKey::NAME),
            Some(ScalarValue::Text("tiny".to_string()))
        );
        assert_eq!(
            doc.eval_lightweight_output(from_file, SocketKey::VECTOR),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blank_parameter_sockets_drive_the_page_and_read_back() {
use crate::data::node_payload::{BlankBackground, BlankUnit};
        use crate::data::payload::Text;

        let mut doc = Document::new();
        let blank = node(&mut doc, NodeKind::Blank);
        let defs = doc.object_sockets(blank);
        let expect = [
            (SocketKey::WIDTH, SocketDir::In, SocketType::Number),
            (SocketKey::HEIGHT, SocketDir::In, SocketType::Number),
            (SocketKey::UNIT, SocketDir::In, SocketType::Text),
            (SocketKey::PPI, SocketDir::In, SocketType::Number),
            (SocketKey::BACKGROUND, SocketDir::In, SocketType::Text),
            (SocketKey::IMAGE, SocketDir::Out, SocketType::Image),
            (SocketKey::WIDTH, SocketDir::Out, SocketType::Number),
            (SocketKey::HEIGHT, SocketDir::Out, SocketType::Number),
            (SocketKey::UNIT, SocketDir::Out, SocketType::Text),
            (SocketKey::PPI, SocketDir::Out, SocketType::Number),
            (SocketKey::BACKGROUND, SocketDir::Out, SocketType::Text),
            (SocketKey::PIXELS, SocketDir::Out, SocketType::Vec2),
        ];
        assert_eq!(defs.len(), expect.len());
        for (key, dir, ty) in expect {
            assert!(
                defs.iter()
                    .any(|def| def.key == key && def.dir == dir && def.ty == ty),
                "{}",
                key.as_str()
            );
        }
        assert!(
            doc.get_socket(blank, SocketKey::PIXELS, SocketDir::In)
                .is_none()
        );
        assert_eq!(
            doc.eval_lightweight_output(blank, SocketKey::PIXELS),
            Some(ScalarValue::Vec2(1920.0, 1080.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(blank, SocketKey::UNIT),
            Some(ScalarValue::Text("px".to_string()))
        );
        assert_eq!(
            doc.eval_lightweight_output(blank, SocketKey::BACKGROUND),
            Some(ScalarValue::Text("white".to_string()))
        );

        let width = doc
            .add_node(
                "w",
                NodePayload::from_params(NodeParams::Value { value: 800.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(width, SocketKey::VALUE, blank, SocketKey::WIDTH)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(blank, SocketKey::WIDTH),
            Some(ScalarValue::Number(800.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(blank, SocketKey::PIXELS),
            Some(ScalarValue::Vec2(800.0, 1080.0))
        );

        let page = doc
            .add_node(
                "page",
                NodePayload::from_params(
                    NodeParams::Blank {
                        width: 2.0,
                        height: 1.0,
                        unit: BlankUnit::Inches,
                        ppi: 100.0,
                        background: BlankBackground::White,
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        gradient: crate::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let unit = doc
            .add_text("unit", Text::new("Pixels"), Transform2D::IDENTITY, None)
            .unwrap();
        doc.connect(unit, SocketKey::TEXT, page, SocketKey::UNIT)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(page, SocketKey::UNIT),
            Some(ScalarValue::Text("px".to_string()))
        );
        assert_eq!(
            doc.eval_lightweight_output(page, SocketKey::WIDTH),
            Some(ScalarValue::Number(200.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(page, SocketKey::PIXELS),
            Some(ScalarValue::Vec2(200.0, 100.0))
        );

        let height = doc
            .add_node(
                "h",
                NodePayload::from_params(NodeParams::Value { value: 40.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(height, SocketKey::VALUE, page, SocketKey::HEIGHT)
            .unwrap();
        let ppi = doc
            .add_node(
                "ppi",
                NodePayload::from_params(NodeParams::Value { value: 200.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(ppi, SocketKey::VALUE, page, SocketKey::PPI)
            .unwrap();
        let background = doc
            .add_text("bg", Text::new("Black"), Transform2D::IDENTITY, None)
            .unwrap();
        doc.connect(background, SocketKey::TEXT, page, SocketKey::BACKGROUND)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(page, SocketKey::PPI),
            Some(ScalarValue::Number(200.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(page, SocketKey::BACKGROUND),
            Some(ScalarValue::Text("black".to_string()))
        );
        assert_eq!(
            doc.eval_lightweight_output(page, SocketKey::PIXELS),
            Some(ScalarValue::Vec2(200.0, 40.0))
        );

        let driven = doc
            .add_node(
                "driven",
                NodePayload::from_params(
                    NodeParams::Blank {
                        width: 1.0,
                        height: 1.0,
                        unit: BlankUnit::Inches,
                        ppi: 72.0,
                        background: BlankBackground::White,
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        gradient: crate::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let unit_px = doc
            .add_text("px", Text::new("px"), Transform2D::IDENTITY, None)
            .unwrap();
        let wide = doc
            .add_node(
                "wide",
                NodePayload::from_params(NodeParams::Value { value: 8.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(unit_px, SocketKey::TEXT, driven, SocketKey::UNIT)
            .unwrap();
        doc.connect(wide, SocketKey::VALUE, driven, SocketKey::WIDTH)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(driven, SocketKey::WIDTH),
            Some(ScalarValue::Number(8.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(driven, SocketKey::HEIGHT),
            Some(ScalarValue::Number(72.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(driven, SocketKey::PIXELS),
            Some(ScalarValue::Vec2(8.0, 72.0))
        );

        let ignored = doc
            .add_text("nope", Text::new("nope"), Transform2D::IDENTITY, None)
            .unwrap();
        doc.connect(ignored, SocketKey::TEXT, driven, SocketKey::BACKGROUND)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(driven, SocketKey::BACKGROUND),
            Some(ScalarValue::Text("white".to_string()))
        );
    }

    #[test]
    fn removing_an_object_drops_its_wires() {
        let mut doc = Document::new();
        let a = image(&mut doc, "a", b"a");
        let b = node(&mut doc, NodeKind::ImageOutput);
        doc.connect(a, SocketKey::IMAGE, b, SocketKey::IMAGE)
            .unwrap();
        assert!(doc.remove_object(a));
        assert_eq!(doc.connection_count(), 0);
    }

    #[test]
    fn output_image_exposes_pull_sockets_and_image_preview_targets() {
        let mut doc = Document::new();
        let src = image(&mut doc, "src", &png(12, 8));
        let inv1 = node(&mut doc, NodeKind::Invert);
        let out1 = node(&mut doc, NodeKind::ImageOutput);
        let dst = image(&mut doc, "dst", &png(4, 4));
        let inv2 = node(&mut doc, NodeKind::Invert);
        let out2 = node(&mut doc, NodeKind::ImageOutput);

        doc.connect(src, SocketKey::IMAGE, inv1, SocketKey::IMAGE)
            .unwrap();
        doc.connect(inv1, SocketKey::IMAGE, out1, SocketKey::IMAGE)
            .unwrap();
        doc.connect(out1, SocketKey::IMAGE, dst, SocketKey::IMAGE)
            .unwrap();
        doc.connect(dst, SocketKey::IMAGE, inv2, SocketKey::IMAGE)
            .unwrap();
        doc.connect(inv2, SocketKey::IMAGE, out2, SocketKey::IMAGE)
            .unwrap();

        assert_eq!(doc.connected_image_preview_targets(out1), vec![dst]);
        assert!(doc.connected_image_preview_targets(out2).is_empty());
        // Direct cycle Img -> Output -> Img is still rejected.
        assert!(
            doc.compatible_inputs(dst, SocketKey::IMAGE, out1)
                .is_empty()
        );
        // Downstream subgraph stops at the stored-asset boundary of `dst`.
        assert_eq!(doc.upstream_subgraph(out2), vec![dst, inv2, out2]);
    }

    #[test]
    fn output_image_lightweight_dims_evaluate_full_resolution() {
        use crate::data::node_payload::ResizeFit;

        let mut doc = Document::new();
        let src = image(&mut doc, "src", &png(10, 6));
        let inv = node(&mut doc, NodeKind::Invert);
        let out = node(&mut doc, NodeKind::ImageOutput);
        doc.connect(src, SocketKey::IMAGE, inv, SocketKey::IMAGE)
            .unwrap();
        doc.connect(inv, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        assert_eq!(
            doc.eval_lightweight_output(out, SocketKey::WIDTH),
            Some(ScalarValue::Number(10.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(out, SocketKey::HEIGHT),
            Some(ScalarValue::Number(6.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(out, SocketKey::VECTOR),
            Some(ScalarValue::Vec2(10.0, 6.0))
        );

        let resize = doc
            .add_node(
                "resize",
                NodePayload::from_params(
                    NodeParams::ResizeImage {
                        filter: crate::ResizeFilter::Lanczos3,
                        fit: ResizeFit::Scale,
                        width: 100,
                        height: 100,
                        scale: 200.0,
                        long_edge: 100,
                        lock_ratio: true,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let xform = doc
            .add_node(
                "xform",
                NodePayload::from_params(
                    NodeParams::Transform {
                        x: 5.0,
                        y: 3.0,
                        rotation: 0.0,
                        scale: 1.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out_xf = node(&mut doc, NodeKind::ImageOutput);
        doc.connect(src, SocketKey::IMAGE, resize, SocketKey::IMAGE)
            .unwrap();
        doc.connect(resize, SocketKey::IMAGE, xform, SocketKey::IMAGE)
            .unwrap();
        doc.connect(xform, SocketKey::IMAGE, out_xf, SocketKey::IMAGE)
            .unwrap();

        assert_eq!(
            doc.eval_lightweight_output(out_xf, SocketKey::WIDTH),
            Some(ScalarValue::Number(25.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(out_xf, SocketKey::HEIGHT),
            Some(ScalarValue::Number(15.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(out_xf, SocketKey::VECTOR),
            Some(ScalarValue::Vec2(25.0, 15.0))
        );

        let blank = node(&mut doc, NodeKind::Blank);
        let out_blank = node(&mut doc, NodeKind::ImageOutput);
        doc.connect(blank, SocketKey::IMAGE, out_blank, SocketKey::IMAGE)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(out_blank, SocketKey::VECTOR),
            Some(ScalarValue::Vec2(1920.0, 1080.0))
        );
    }

    #[test]
    fn create_outline_connected_text_and_path_targets() {
        let mut doc = Document::new();
        let text_id = doc
            .add_text("T", crate::Text::new("ABC"), Transform2D::IDENTITY, None)
            .unwrap();
        let outline_id = node(&mut doc, NodeKind::CreateOutline);
        let path_id = doc
            .add_path(
                "P",
                crate::VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(text_id, SocketKey::TEXT, outline_id, SocketKey::TEXT)
            .unwrap();
        doc.connect(outline_id, SocketKey::PATH, path_id, SocketKey::PATH)
            .unwrap();

        let (src_id, src_text) = doc
            .connected_text_source(outline_id)
            .expect("connected text source");
        assert_eq!(src_id, text_id);
        assert_eq!(src_text.content.as_ref(), "ABC");
        assert_eq!(doc.connected_path_targets(outline_id), vec![path_id]);
    }

    fn raster_node(doc: &mut Document, scale: f32) -> ObjectId {
        doc.add_node(
            "Rasterize",
            NodePayload::from_params(NodeParams::Rasterize { scale }, false),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap()
    }

    #[test]
    fn rasterize_width_and_height_follow_canvas_units() {
        let mut doc = Document::new();
        let path = doc
            .add_path(
                "Rect",
                VectorPath::rectangle(80.0, 40.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let raster = raster_node(&mut doc, 1.0);
        doc.connect(path, SocketKey::OBJECT, raster, SocketKey::OBJECT)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::WIDTH),
            Some(ScalarValue::Number(80.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::HEIGHT),
            Some(ScalarValue::Number(40.0))
        );

        assert!(doc.replace_payload(
            raster,
            Payload::Node(NodePayload::from_params(
                NodeParams::Rasterize { scale: 2.0 },
                false,
            )),
        ));
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::WIDTH),
            Some(ScalarValue::Number(160.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::HEIGHT),
            Some(ScalarValue::Number(80.0))
        );

        let photo = image(&mut doc, "pixels", &png(8, 8));
        assert!(
            doc.connect(photo, SocketKey::IMAGE, raster, SocketKey::OBJECT)
                .is_err()
        );
    }

    #[test]
    fn rasterize_path_input_wins_and_outline_uses_text_box() {
        let mut doc = Document::new();
        let wide = doc
            .add_path(
                "Wide",
                VectorPath::rectangle(80.0, 40.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let small = doc
            .add_path(
                "Small",
                VectorPath::rectangle(20.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let raster = raster_node(&mut doc, 1.0);
        doc.connect(wide, SocketKey::OBJECT, raster, SocketKey::OBJECT)
            .unwrap();
        doc.connect(small, SocketKey::PATH, raster, SocketKey::PATH)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::WIDTH),
            Some(ScalarValue::Number(20.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::HEIGHT),
            Some(ScalarValue::Number(10.0))
        );

        let text_id = doc
            .add_text("Label", crate::Text::new("4K"), Transform2D::IDENTITY, None)
            .unwrap();
        let outline = doc
            .add_node(
                "Outline",
                NodePayload::new(NodeKind::CreateOutline),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(text_id, SocketKey::TEXT, outline, SocketKey::TEXT)
            .unwrap();
        let (path_wire, _) = doc.connection_to_input(raster, SocketKey::PATH).unwrap();
        assert!(doc.disconnect(path_wire));
        doc.connect(outline, SocketKey::PATH, raster, SocketKey::PATH)
            .unwrap();
        let bounds = doc.object_raster_bounds(text_id).unwrap();
        let (width, height) = crate::raster_pixel_size(bounds, 1.0);
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::WIDTH),
            Some(ScalarValue::Number(width as f32))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::HEIGHT),
            Some(ScalarValue::Number(height as f32))
        );
    }

    #[test]
    fn rasterize_x5_clamps_long_edge_and_shares_the_reduced_scale() {
        let mut doc = Document::new();
        let path = doc
            .add_path(
                "Wide",
                VectorPath::rectangle(1000.0, 100.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let raster = raster_node(&mut doc, 5.0);
        doc.connect(path, SocketKey::OBJECT, raster, SocketKey::OBJECT)
            .unwrap();
        let width = doc
            .eval_lightweight_output(raster, SocketKey::WIDTH)
            .and_then(|v| v.as_number())
            .unwrap();
        let height = doc
            .eval_lightweight_output(raster, SocketKey::HEIGHT)
            .and_then(|v| v.as_number())
            .unwrap();
        let long_px = (1000.0_f32 * 5.0).min(4096.0);
        let short_px = ((100.0_f32 * long_px) / 1000.0).round();
        assert_eq!(long_px, 4096.0);
        assert_eq!(width, 4096.0);
        assert_eq!(height, short_px);
        assert!(short_px < 500.0);
    }

    #[test]
    fn rasterize_image_reports_canvas_box_not_file_pixels() {
        let mut doc = Document::new();
        let photo = doc
            .add_image(
                "photo",
                100.0,
                50.0,
                &png(400, 200),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let raster = raster_node(&mut doc, 1.0);
        doc.connect(photo, SocketKey::OBJECT, raster, SocketKey::OBJECT)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(photo, SocketKey::WIDTH),
            Some(ScalarValue::Number(400.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::WIDTH),
            Some(ScalarValue::Number(100.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::HEIGHT),
            Some(ScalarValue::Number(50.0))
        );
    }

    #[test]
    fn rasterize_source_resize_changes_later_pixel_size() {
        let mut doc = Document::new();
        let path = doc
            .add_path(
                "Rect",
                VectorPath::rectangle(80.0, 40.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let raster = raster_node(&mut doc, 1.0);
        doc.connect(path, SocketKey::OBJECT, raster, SocketKey::OBJECT)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::WIDTH),
            Some(ScalarValue::Number(80.0))
        );
        assert!(doc.replace_payload(path, Payload::Path(VectorPath::rectangle(120.0, 30.0, 0.0)),));
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::WIDTH),
            Some(ScalarValue::Number(120.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, SocketKey::HEIGHT),
            Some(ScalarValue::Number(30.0))
        );
    }

    #[test]
    fn rasterize_with_nothing_connected_has_no_size() {
        let mut doc = Document::new();
        let raster = raster_node(&mut doc, 2.0);
        assert_eq!(doc.eval_lightweight_output(raster, SocketKey::WIDTH), None);
        assert_eq!(doc.eval_lightweight_output(raster, SocketKey::HEIGHT), None);
    }

    #[test]
    fn tile_full_dims_expand_keep_size_and_follow_number_sockets() {
        use crate::TileSizeMode;

        let mut doc = Document::new();
        let noise = doc
            .add_node(
                "Noise",
                NodePayload::from_params(
                    NodeParams::Noise(NoiseParams {
                        width: 128,
                        height: 128,
                        ..NoiseParams::default()
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let tile = doc
            .add_node(
                "Tile",
                NodePayload::from_params(
                    NodeParams::Tile {
                        size_mode: TileSizeMode::Expand,
                        columns: 5,
                        rows: 5,
                        mirror_x: false,
                        mirror_y: false,
                        offset_x: 0.0,
                        offset_y: 0.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(noise, SocketKey::IMAGE, tile, SocketKey::IMAGE)
            .unwrap();
        assert_eq!(
            doc.wired_image_pixel_size(tile, SocketKey::IMAGE),
            Some((128, 128))
        );
        let mut stack = HashSet::new();
        assert_eq!(doc.eval_image_full_dims(tile, &mut stack), Some((640, 640)));

        let cols = doc
            .add_node(
                "Cols",
                NodePayload::from_params(NodeParams::Value { value: 4.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let rows = doc
            .add_node(
                "Rows",
                NodePayload::from_params(NodeParams::Value { value: 3.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(cols, SocketKey::VALUE, tile, SocketKey::COLUMNS)
            .unwrap();
        doc.connect(rows, SocketKey::VALUE, tile, SocketKey::ROWS)
            .unwrap();
        let mut stack = HashSet::new();
        assert_eq!(doc.eval_image_full_dims(tile, &mut stack), Some((512, 384)));

        let keep = doc
            .add_node(
                "Keep",
                NodePayload::from_params(
                    NodeParams::Tile {
                        size_mode: TileSizeMode::KeepSize,
                        columns: 5,
                        rows: 5,
                        mirror_x: false,
                        mirror_y: false,
                        offset_x: 0.0,
                        offset_y: 0.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(noise, SocketKey::IMAGE, keep, SocketKey::IMAGE)
            .unwrap();
        let mut stack = HashSet::new();
        assert_eq!(doc.eval_image_full_dims(keep, &mut stack), Some((128, 128)));
    }

    #[test]
    fn color_and_color_ramp_eval_color_output_and_dims() {
        let mut doc = Document::new();
        let color = doc
            .add_node(
                "Color",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 0.25,
                        g: 0.5,
                        b: 0.75,
                        a: 0.8,
                        is_gradient: false,
                        gradient: crate::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let val = doc
            .add_node(
                "Val",
                NodePayload::from_params(NodeParams::Value { value: 0.5 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let ramp = doc
            .add_node(
                "Ramp",
                NodePayload::new(NodeKind::ColorRamp),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(val, SocketKey::VALUE, ramp, SocketKey::FACTOR)
            .unwrap();

        assert_eq!(
            doc.eval_color_output(color, SocketKey::COLOR),
            Some(crate::Rgba {
                r: 0.25,
                g: 0.5,
                b: 0.75,
                a: 0.8,
            })
        );
        let sampled = doc.eval_color_output(ramp, SocketKey::COLOR).unwrap();
        assert!((sampled.r - 0.5).abs() < 1e-4);
        assert!((sampled.g - 0.5).abs() < 1e-4);
        assert!((sampled.b - 0.5).abs() < 1e-4);
        assert!((sampled.a - 1.0).abs() < 1e-4);

        let mut stack = HashSet::new();
        assert_eq!(doc.eval_image_full_dims(color, &mut stack), Some((512, 512)));
        let mut stack = HashSet::new();
        assert_eq!(doc.eval_image_full_dims(ramp, &mut stack), Some((512, 512)));
    }

    #[test]
    fn boolean_logic_compare_and_if_else_eval() {
        use crate::data::bool_nodes::{CompareDataType, CompareOp, CompareVecMode, LogicOp};
        use crate::data::node_payload::GroupPortValue;

        let mut doc = Document::new();
        let b_true = doc
            .add_node(
                "True",
                NodePayload::from_params(NodeParams::Boolean { value: true }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let b_false = doc
            .add_node(
                "False",
                NodePayload::from_params(NodeParams::Boolean { value: false }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let not_node = doc
            .add_node(
                "Not",
                NodePayload::from_params(
                    NodeParams::Logic {
                        op: LogicOp::Not,
                        a: false,
                        b: true,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(b_true, SocketKey::VALUE, not_node, SocketKey::A)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(not_node, SocketKey::RESULT),
            Some(ScalarValue::Bool(false))
        );
        assert!(
            doc.get_socket(not_node, SocketKey::B, SocketDir::In)
                .is_none()
        );

        let cmp_num = doc
            .add_node(
                "CmpNum",
                NodePayload::from_params(
                    NodeParams::Compare {
                        data_type: CompareDataType::Number,
                        op: CompareOp::Equal,
                        vec_mode: CompareVecMode::ElementWise,
                        epsilon: 0.01,
                        a_num: 1.0,
                        b_num: 1.005,
                        a_vec: [0.0, 0.0],
                        b_vec: [0.0, 0.0],
                        a_color: [1.0, 1.0, 1.0, 1.0],
                        b_color: [0.0, 0.0, 0.0, 1.0],
                        a_text: String::new(),
                        b_text: String::new(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(cmp_num, SocketKey::RESULT),
            Some(ScalarValue::Bool(true))
        );

        // IfElse (Number) switching between inline and wired branches
        let v10 = doc
            .add_node(
                "Ten",
                NodePayload::from_params(NodeParams::Value { value: 10.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let if_num = doc
            .add_node(
                "IfNum",
                NodePayload::from_params(
                    NodeParams::IfElse {
                        data_type: SocketType::Number,
                        condition: false,
                        true_value: GroupPortValue::Number(0.0),
                        false_value: GroupPortValue::Number(42.0),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(v10, SocketKey::VALUE, if_num, SocketKey::TRUE)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(if_num, SocketKey::RESULT),
            Some(ScalarValue::Number(42.0))
        );
        doc.connect(b_true, SocketKey::VALUE, if_num, SocketKey::CONDITION)
            .unwrap();
        assert_eq!(
            doc.eval_lightweight_output(if_num, SocketKey::RESULT),
            Some(ScalarValue::Number(10.0))
        );

        // IfElse (Color) with inline values
        let if_col = doc
            .add_node(
                "IfCol",
                NodePayload::from_params(
                    NodeParams::IfElse {
                        data_type: SocketType::Color,
                        condition: true,
                        true_value: GroupPortValue::Color([1.0, 0.0, 0.0, 1.0]),
                        false_value: GroupPortValue::Color([0.0, 0.0, 1.0, 1.0]),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        assert_eq!(
            doc.eval_color_output(if_col, SocketKey::RESULT),
            Some(crate::Rgba::new(1.0, 0.0, 0.0, 1.0))
        );
        doc.connect(b_false, SocketKey::VALUE, if_col, SocketKey::CONDITION)
            .unwrap();
        assert_eq!(
            doc.eval_color_output(if_col, SocketKey::RESULT),
            Some(crate::Rgba::new(0.0, 0.0, 1.0, 1.0))
        );
    }

    #[test]
    fn reroute_auto_type_mask_chain_and_dissolve() {
        use crate::ops::{ConnectSockets, DissolveReroute, OpResult};
        use crate::session::Session;

        let mut doc = Document::new();
        let img = image(&mut doc, "img", &png(8, 6));
        let txt = doc
            .add_text("txt", crate::Text::new("hi"), Transform2D::IDENTITY, None)
            .unwrap();
        let r1 = node(&mut doc, NodeKind::Reroute);
        let r2 = node(&mut doc, NodeKind::Reroute);
        let mix = node(&mut doc, NodeKind::Mix);
        let inv = node(&mut doc, NodeKind::Invert);
        let levels = node(&mut doc, NodeKind::Levels);

        // Fresh reroute is untyped `Any` and stays 24x24 even when collapsed.
        assert_eq!(
            doc.get_socket(r1, SocketKey::INPUT, SocketDir::In).map(|d| d.ty),
            Some(SocketType::Any)
        );
        assert_eq!(NodePayload::computed_height(&NodeParams::Reroute, true), 24.0);

        // Mask-first ordering: connecting Mix.factor (Number, mask) then Invert.image (Image)
        // must succeed and infer `Image` across chained reroutes.
        doc.connect(r1, SocketKey::OUTPUT, r2, SocketKey::INPUT)
            .unwrap();
        doc.connect(r2, SocketKey::OUTPUT, mix, SocketKey::FACTOR)
            .unwrap();
        assert_eq!(
            doc.get_socket(r1, SocketKey::INPUT, SocketDir::In)
                .map(|d| (d.ty, d.mask)),
            Some((SocketType::Number, true))
        );
        doc.connect(r2, SocketKey::OUTPUT, inv, SocketKey::IMAGE)
            .unwrap();
        assert_eq!(
            doc.get_socket(r1, SocketKey::INPUT, SocketDir::In).map(|d| d.ty),
            Some(SocketType::Image)
        );
        // Non-mask Number socket must now be rejected.
        assert_eq!(
            doc.connect(r2, SocketKey::OUTPUT, levels, SocketKey::GAMMA),
            Err(DocumentError::IncompatibleSockets)
        );
        // Text cannot feed an Image-constrained reroute.
        assert_eq!(
            doc.connect(txt, SocketKey::TEXT, r1, SocketKey::INPUT),
            Err(DocumentError::IncompatibleSockets)
        );
        // Image feeds both downstream targets and resolves pixel dims.
        doc.connect(img, SocketKey::IMAGE, r1, SocketKey::INPUT)
            .unwrap();
        assert_eq!(doc.wired_image_pixel_size(inv, SocketKey::IMAGE), Some((8, 6)));

        // DissolveReroute reconnects input to all outputs in one undo step.
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let s_img = session
            .document_mut()
            .add_image("src", 8.0, 8.0, &png(8, 8), Transform2D::IDENTITY, None)
            .unwrap();
        let s_hub = node(session.document_mut(), NodeKind::Reroute);
        let s_inv = node(session.document_mut(), NodeKind::Invert);
        let s_out = node(session.document_mut(), NodeKind::ImageOutput);
        session
            .exec(ConnectSockets {
                from_object: s_img,
                from_socket: SocketKey::IMAGE,
                to_object: s_hub,
                to_socket: SocketKey::INPUT,
            })
            .is_done();
        session
            .exec(ConnectSockets {
                from_object: s_hub,
                from_socket: SocketKey::OUTPUT,
                to_object: s_inv,
                to_socket: SocketKey::IMAGE,
            })
            .is_done();
        session
            .exec(ConnectSockets {
                from_object: s_hub,
                from_socket: SocketKey::OUTPUT,
                to_object: s_out,
                to_socket: SocketKey::IMAGE,
            })
            .is_done();
        let OpResult::Done(()) = session.exec(DissolveReroute { id: s_hub }) else {
            panic!("dissolve failed");
        };
        assert!(session.document().object(s_hub).is_none());
        assert_eq!(
            session
                .document()
                .connection_to_input(s_inv, SocketKey::IMAGE)
                .map(|(_, c)| c.from_object),
            Some(s_img)
        );
        assert_eq!(
            session
                .document()
                .connection_to_input(s_out, SocketKey::IMAGE)
                .map(|(_, c)| c.from_object),
            Some(s_img)
        );
        assert!(session.undo());
        assert!(session.document().object(s_hub).is_some());
        assert_eq!(
            session
                .document()
                .connection_to_input(s_inv, SocketKey::IMAGE)
                .map(|(_, c)| c.from_object),
            Some(s_hub)
        );
    }

    #[test]
    fn handle_sockets_enforce_tags_and_propagate_through_reroute_and_v3() {
        use crate::data::{CustomNodeData, CustomNodeParamDef, CustomParamKind, HandleTag};
        use crate::io::{load_duckx, save_duckx};

        assert_eq!(HandleTag::intern("model"), Some(HandleTag::MODEL));
        assert_eq!(HandleTag::intern("  vae "), Some(HandleTag::VAE));
        assert_eq!(
            HandleTag::intern("sam_model").map(|t| t.as_str()),
            Some("SAM_MODEL")
        );
        assert!(HandleTag::intern("bad tag").is_none());
        assert!(HandleTag::intern("bad.tag").is_none());

        let model_key = SocketKey::intern("model").unwrap();
        let vae_key = SocketKey::intern("vae").unwrap();
        let any_handle_key = SocketKey::intern("any_handle").unwrap();

        let mut doc = Document::new();
        let loader = doc
            .add_node(
                "Load Checkpoint",
                NodePayload::from_params(
                    NodeParams::Custom(CustomNodeData {
                        type_id: "comfy.checkpoint_loader".into(),
                        plugin_id: String::new(),
                        plugin_name: String::new(),
                        title: "Load Checkpoint".into(),
                        schema_version: 1,
                        sockets: vec![
                            SocketDef::handle_out(model_key, Some(HandleTag::MODEL)),
                            SocketDef::handle_out(vae_key, Some(HandleTag::VAE)),
                        ],
                        param_defs: vec![CustomNodeParamDef {
                            key: "ckpt_name".into(),
                            label: "Checkpoint".into(),
                            kind: CustomParamKind::ModelFile {
                                category: "checkpoints".into(),
                                extensions: vec!["safetensors".into(), "ckpt".into()],
                                source_url: Some("https://huggingface.co/Comfy-Org/lotus".into()),
                                example_files: vec!["lotus-depth-d-v1-1.safetensors".into()],
                                hint: Some("Place in models/checkpoints/".into()),
                            },
                            default: serde_json::json!(""),
                        }],
                        params: serde_json::json!({ "ckpt_name": "flux1-dev.safetensors" }),
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        let sampler = doc
            .add_node(
                "KSampler",
                NodePayload::from_params(
                    NodeParams::Custom(CustomNodeData {
                        type_id: "comfy.ksampler".into(),
                        plugin_id: String::new(),
                        plugin_name: String::new(),
                        title: "KSampler".into(),
                        schema_version: 1,
                        sockets: vec![
                            SocketDef::handle_in(model_key, Some(HandleTag::MODEL)),
                            SocketDef::handle_in(vae_key, Some(HandleTag::VAE)),
                            SocketDef::handle_in(any_handle_key, None),
                        ],
                        param_defs: Vec::new(),
                        params: serde_json::json!({}),
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        // Mismatched tags are rejected; matching tags and untagged handle inputs succeed.
        assert_eq!(
            doc.connect(loader, model_key, sampler, vae_key),
            Err(DocumentError::IncompatibleSockets)
        );
        doc.connect(loader, model_key, sampler, model_key).unwrap();
        doc.connect(loader, vae_key, sampler, any_handle_key)
            .unwrap();

        // Reroute propagates Handle + HandleTag cleanly.
        let hub = doc
            .add_node(
                "Hub",
                NodePayload::new(NodeKind::Reroute),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(loader, vae_key, hub, SocketKey::INPUT).unwrap();
        let hub_out = doc
            .get_socket(hub, SocketKey::OUTPUT, SocketDir::Out)
            .unwrap();
        assert_eq!(hub_out.ty, SocketType::Handle);
        assert_eq!(hub_out.handle_tag, Some(HandleTag::VAE));

        // Wrong tag through Reroute is rejected; matching tag succeeds.
        assert_eq!(
            doc.connect(hub, SocketKey::OUTPUT, sampler, model_key),
            Err(DocumentError::IncompatibleSockets)
        );
        doc.connect(hub, SocketKey::OUTPUT, sampler, vae_key)
            .unwrap();

        // Round-trip through .duckx v3 preserves ModelFile param schema, handle_tag, and wires.
        let bytes = save_duckx(&doc).unwrap();
        let loaded = load_duckx(&bytes).unwrap();

        assert_eq!(loaded.connection_count(), doc.connection_count());
        let loaded_loader = loaded
            .objects_by_name("Load Checkpoint")
            .into_iter()
            .next()
            .unwrap();
        let loaded_out = loaded
            .get_socket(loaded_loader, model_key, SocketDir::Out)
            .unwrap();
        assert_eq!(loaded_out.ty, SocketType::Handle);
        assert_eq!(loaded_out.handle_tag, Some(HandleTag::MODEL));
        let Some(Payload::Node(node)) = loaded.object_payload(loaded_loader) else {
            panic!("expected node payload");
        };
        let NodeParams::Custom(custom) = node.params else {
            panic!("expected custom node");
        };
        assert_eq!(custom.params["ckpt_name"], "flux1-dev.safetensors");
        assert!(matches!(
            &custom.param_defs[0].kind,
            CustomParamKind::ModelFile {
                category,
                extensions,
                source_url,
                example_files,
                hint,
            } if category == "checkpoints"
                && extensions == &["safetensors", "ckpt"]
                && source_url.as_deref() == Some("https://huggingface.co/Comfy-Org/lotus")
                && example_files == &["lotus-depth-d-v1-1.safetensors"]
                && hint.as_deref() == Some("Place in models/checkpoints/")
        ));
    }

    #[test]
    fn text_nodes_eval_and_duckx_round_trip() {
        use crate::io::{load_duckx, save_duckx};
        use crate::{
            ParseTextTarget, SliceSplitMode, TextMatchOp, TextTransformOp, ToTextColorFormat,
            ToTextDataType, Transform2D,
        };

        let mut doc = Document::new();
        let add = |doc: &mut Document, name: &str, params: NodeParams| {
            doc.add_node(
                name,
                NodePayload::from_params(params, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap()
        };

        let n_text = add(
            &mut doc,
            "Txt",
            NodeParams::Text {
                value: "My Banner 2026!".into(),
            },
        );
        let n_to_num = add(
            &mut doc,
            "ToNum",
            NodeParams::ToText {
                data_type: ToTextDataType::Number,
                number: 7.0,
                bool_val: false,
                vec2: [0.0, 0.0],
                color: [1.0, 1.0, 1.0, 1.0],
                decimals: 0,
                pad_width: 3,
                color_format: ToTextColorFormat::Hex,
            },
        );
        let n_to_col = add(
            &mut doc,
            "ToCol",
            NodeParams::ToText {
                data_type: ToTextDataType::Color,
                number: 0.0,
                bool_val: false,
                vec2: [0.0, 0.0],
                color: [1.0, 0.5, 0.0, 1.0],
                decimals: -1,
                pad_width: 0,
                color_format: ToTextColorFormat::Hex,
            },
        );
        let n_parse_num = add(
            &mut doc,
            "ParseNum",
            NodeParams::ParseText {
                target: ParseTextTarget::Number,
                text: "42.5".into(),
                fallback_num: 0.0,
                fallback_bool: false,
                fallback_color: [1.0, 1.0, 1.0, 1.0],
            },
        );
        let n_parse_col = add(
            &mut doc,
            "ParseCol",
            NodeParams::ParseText {
                target: ParseTextTarget::Color,
                text: String::new(),
                fallback_num: 0.0,
                fallback_bool: false,
                fallback_color: [0.0, 0.0, 0.0, 1.0],
            },
        );
        doc.connect(n_to_col, SocketKey::TEXT, n_parse_col, SocketKey::TEXT)
            .unwrap();

        let n_join = add(
            &mut doc,
            "Join",
            NodeParams::JoinText {
                delimiter: " - ".into(),
                skip_empty: true,
            },
        );
        doc.connect(n_text, SocketKey::TEXT, n_join, SocketKey::TEXTS)
            .unwrap();
        doc.connect(n_to_num, SocketKey::TEXT, n_join, SocketKey::TEXTS)
            .unwrap();

        let n_tpl = add(
            &mut doc,
            "Tpl",
            NodeParams::TextTemplate {
                template: "{a}_{b}".into(),
                slot_count: 2,
                slot_defaults: vec![String::new(), String::new()],
            },
        );
        doc.connect(n_text, SocketKey::TEXT, n_tpl, SocketKey::A)
            .unwrap();
        doc.connect(n_to_num, SocketKey::TEXT, n_tpl, SocketKey::B)
            .unwrap();

        let n_slug = add(
            &mut doc,
            "Slug",
            NodeParams::TextTransform {
                op: TextTransformOp::Slugify,
                text: String::new(),
                width: 40,
            },
        );
        doc.connect(n_tpl, SocketKey::TEXT, n_slug, SocketKey::TEXT)
            .unwrap();

        let n_rep = add(
            &mut doc,
            "Rep",
            NodeParams::ReplaceText {
                text: "v1 v2".into(),
                find: r"v(\d)".into(),
                replace: "ver$1".into(),
                use_regex: true,
                case_sensitive: true,
                replace_all: true,
            },
        );
        let n_slice = add(
            &mut doc,
            "Slice",
            NodeParams::SliceSplitText {
                mode: SliceSplitMode::SplitPick,
                text: "a,b,c".into(),
                start: 0,
                length: -1,
                delimiter: ",".into(),
                index: -1,
                pattern: String::new(),
            },
        );
        let n_info = add(
            &mut doc,
            "Info",
            NodeParams::TextInfo {
                text: "one two\nthree".into(),
            },
        );
        let n_match = add(
            &mut doc,
            "Match",
            NodeParams::TextMatch {
                op: TextMatchOp::Contains,
                text: String::new(),
                pattern: "banner".into(),
                case_sensitive: false,
            },
        );
        doc.connect(n_slug, SocketKey::TEXT, n_match, SocketKey::TEXT)
            .unwrap();

        let n_out_text = add(&mut doc, "OutText", NodeParams::Output);
        doc.connect(n_slug, SocketKey::TEXT, n_out_text, SocketKey::INPUT)
            .unwrap();
        let n_out_bool = add(&mut doc, "OutBool", NodeParams::Output);
        doc.connect(n_match, SocketKey::RESULT, n_out_bool, SocketKey::INPUT)
            .unwrap();

        assert_eq!(
            doc.eval_lightweight_output(n_to_num, SocketKey::TEXT),
            Some(ScalarValue::Text("007".into()))
        );
        assert_eq!(
            doc.eval_lightweight_output(n_parse_num, SocketKey::VALUE),
            Some(ScalarValue::Number(42.5))
        );
        assert_eq!(
            doc.eval_lightweight_output(n_parse_col, SocketKey::VALID),
            Some(ScalarValue::Bool(true))
        );
        let parsed_col = doc.eval_color_output(n_parse_col, SocketKey::VALUE).unwrap();
        assert!((parsed_col.r - 1.0).abs() < 1e-3 && (parsed_col.g - 128.0 / 255.0).abs() < 1e-3);
        assert_eq!(
            doc.eval_lightweight_output(n_join, SocketKey::TEXT),
            Some(ScalarValue::Text("My Banner 2026! - 007".into()))
        );
        assert_eq!(
            doc.eval_lightweight_output(n_out_text, SocketKey::INPUT),
            Some(ScalarValue::Text("my-banner-2026-007".into()))
        );
        assert_eq!(
            doc.eval_lightweight_output(n_out_bool, SocketKey::INPUT),
            Some(ScalarValue::Bool(true))
        );
        assert_eq!(
            doc.eval_lightweight_output(n_rep, SocketKey::COUNT),
            Some(ScalarValue::Number(2.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(n_slice, SocketKey::TEXT),
            Some(ScalarValue::Text("c".into()))
        );
        assert_eq!(
            doc.eval_lightweight_output(n_info, SocketKey::WORDS),
            Some(ScalarValue::Number(3.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(n_info, SocketKey::LINES),
            Some(ScalarValue::Number(2.0))
        );

        let bytes = save_duckx(&doc).unwrap();
        let loaded = load_duckx(&bytes).unwrap();
        let l_out_text = loaded.objects_by_name("OutText")[0];
        let l_out_bool = loaded.objects_by_name("OutBool")[0];
        let l_parse_col = loaded.objects_by_name("ParseCol")[0];
        assert_eq!(
            loaded.eval_lightweight_output(l_out_text, SocketKey::INPUT),
            Some(ScalarValue::Text("my-banner-2026-007".into()))
        );
        assert_eq!(
            loaded.eval_lightweight_output(l_out_bool, SocketKey::INPUT),
            Some(ScalarValue::Bool(true))
        );
        assert_eq!(
            loaded.eval_lightweight_output(l_parse_col, SocketKey::VALID),
            Some(ScalarValue::Bool(true))
        );
    }

    #[test]
    fn text_to_image_and_image_to_text_round_trip_and_undo() {
        use crate::io::{load_duckx, save_duckx};
        use crate::{
            ImageToTextParams, OcrNodeEngine, OcrNodeOutputMode, OpResult, Session,
            SetOcrNodeOutput, TextToImageParams, Transform2D, Vec2,
        };

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(n_text) = session.exec(crate::AddObject {
            name: "Src".into(),
            object: crate::NewObject::Node(NodePayload::from_params(
                NodeParams::Text {
                    value: "Line 1\nLine 2".into(),
                },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        let OpResult::Done(n_tti) = session.exec(crate::AddObject {
            name: "TTI".into(),
            object: crate::NewObject::Node(NodePayload::from_params(
                NodeParams::TextToImage(TextToImageParams {
                    width: 320,
                    height: 0,
                    font_size: 40.0,
                    line_height: 1.2,
                    padding: 10,
                    ..Default::default()
                }),
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        let OpResult::Done(n_ocr) = session.exec(crate::AddObject {
            name: "OCR".into(),
            object: crate::NewObject::Node(NodePayload::from_params(
                NodeParams::ImageToText(ImageToTextParams {
                    engine: OcrNodeEngine::OpenThaiV2,
                    output_mode: OcrNodeOutputMode::Markdown,
                    last_text: String::new(),
                }),
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        assert!(
            session
                .exec(crate::ConnectSockets {
                    from_object: n_text,
                    from_socket: SocketKey::TEXT,
                    to_object: n_tti,
                    to_socket: SocketKey::TEXT,
                })
                .is_done()
        );

        assert_eq!(
            session
                .document()
                .eval_lightweight_output(n_tti, SocketKey::WIDTH),
            Some(ScalarValue::Number(320.0))
        );
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(n_tti, SocketKey::HEIGHT),
            Some(ScalarValue::Number(116.0))
        );

        assert!(
            session
                .exec(SetOcrNodeOutput {
                    id: n_ocr,
                    text: "สวัสดี OCR".into(),
                })
                .is_done()
        );
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(n_ocr, SocketKey::TEXT),
            Some(ScalarValue::Text("สวัสดี OCR".into()))
        );
        assert!(session.undo());
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(n_ocr, SocketKey::TEXT),
            Some(ScalarValue::Text(String::new()))
        );
        assert!(session.redo());

        let bytes = save_duckx(session.document()).unwrap();
        let loaded = load_duckx(&bytes).unwrap();
        let l_ocr = loaded.objects_by_name("OCR")[0];
        let l_tti = loaded.objects_by_name("TTI")[0];
        assert_eq!(
            loaded.eval_lightweight_output(l_ocr, SocketKey::TEXT),
            Some(ScalarValue::Text("สวัสดี OCR".into()))
        );
        assert_eq!(
            loaded.eval_lightweight_output(l_tti, SocketKey::WIDTH),
            Some(ScalarValue::Number(320.0))
        );
    }

}
