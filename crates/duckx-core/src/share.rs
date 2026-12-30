//! Compact URL/hash-parameter share-code codec for Duckx Canvas objects.
//!
//! Currently supports [`ShareScope::Nodes`] (Step 1: processing nodes, `NodeGroup`
//! subtrees, internal wires, and pinned group-port bindings). Future scopes can reuse
//! the same binary envelope (`MAGIC | HEADER | PAYLOAD | CRC32`) encoded in Base58.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};

use crate::data::{
    AxialFringe, BlankBackground, BlankGradient, BlankGradientStop, BlankUnit, BlendLayer,
    BlendMode, BokehShape, ChannelMode, ColorRampColorMode, ColorRampHueInterpolation,
    ColorRampInterpolation, ColorRampParams, ColorRampStop, CompareDataType, CompareOp,
    CompareVecMode, CustomNodeData, Document, FilterMode,
    GroupPort,
    ClampMode, GroupPortNumberConfig, GroupPortValue, ImageInputSource, LensEffects, LogicOp, MapRangeInterpolation, MathOp,
    NodeGroupData, NodeKind, NodeParams, NodePayload, NoiseColorMode, NoiseDimension, NoiseFractal,
    NoiseKind, NoiseMetric, NoiseParams, OutputImageFormat, OutputSettings, Payload,
    PreviewResolution, ResizeFilter, ResizeFit, SocketDir, SocketKey, SocketType, TileSizeMode,
    VectorMathOp, VectorSpace, VectorXyMode, WorleyFeature, default_blend_layer_name, is_node_group,
    sanitize_compare_epsilon,
};
use crate::math::Vec2;
use crate::{ObjectId, SocketDef};

const SHARE_MAGIC: u8 = 0xD5;
const SHARE_VERSION_V1: u8 = 1;
const FLAG_COMPRESSED: u8 = 0x10;
const SCOPE_NODES_BITS: u8 = 0x00;

/// Maximum accepted share-code string length (before Base58 decode).
pub const MAX_SHARE_CODE_LEN: usize = 64 * 1024;
/// Maximum decompressed postcard payload size (guards against deflate zip bombs).
pub const MAX_DECOMPRESSED_BYTES: usize = 256 * 1024;
/// Maximum number of nodes permitted in a single share payload.
pub const MAX_SHARED_NODES: usize = 1024;
/// Maximum number of wires permitted in a single share payload.
pub const MAX_SHARED_CONNECTIONS: usize = 4096;
/// Maximum serialized JSON byte length for a single [`NodeParams::Custom`] node.
pub const MAX_CUSTOM_NODE_JSON_BYTES: usize = 32 * 1024;

/// Payload object scope encoded in the share header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareScope {
    Nodes,
}

/// Errors produced when capturing, encoding, or decoding a share code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareError {
    NoNodes,
    TooManyNodes,
    TooManyConnections,
    CodeTooLong,
    InvalidBase58,
    InvalidFormat,
    UnsupportedVersion(u8),
    UnsupportedScope(u8),
    ChecksumMismatch,
    DecompressFailed,
    PayloadTooLarge,
    DecodeFailed,
    InvalidGraph(&'static str),
}

impl fmt::Display for ShareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoNodes => write!(f, "selection contains no node objects to share"),
            Self::TooManyNodes => write!(f, "too many nodes to share (max {MAX_SHARED_NODES})"),
            Self::TooManyConnections => {
                write!(
                    f,
                    "too many connections to share (max {MAX_SHARED_CONNECTIONS})"
                )
            }
            Self::CodeTooLong => {
                write!(
                    f,
                    "share code exceeds maximum length ({MAX_SHARE_CODE_LEN} chars)"
                )
            }
            Self::InvalidBase58 => write!(f, "invalid Base58 share code"),
            Self::InvalidFormat => write!(f, "invalid share code envelope"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported share code version {v}"),
            Self::UnsupportedScope(s) => write!(f, "unsupported share code scope {s}"),
            Self::ChecksumMismatch => write!(f, "share code checksum mismatch"),
            Self::DecompressFailed => write!(f, "failed to decompress share payload"),
            Self::PayloadTooLarge => {
                write!(
                    f,
                    "share payload exceeds limit ({MAX_DECOMPRESSED_BYTES} bytes)"
                )
            }
            Self::DecodeFailed => write!(f, "failed to decode share payload"),
            Self::InvalidGraph(reason) => write!(f, "invalid shared node graph: {reason}"),
        }
    }
}

impl std::error::Error for ShareError {}

/// Options controlling what gets stripped or preserved during share encoding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShareEncodeOptions {
    /// Keep local filesystem paths on [`NodeParams::ImageInput`]. Defaults to `false` for privacy.
    pub keep_local_paths: bool,
}

/// Encoded share-code output and diagnostic byte/count metrics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShareEncodeOutput {
    pub code: String,
    pub version: u8,
    pub compressed: bool,
    pub raw_bytes: usize,
    pub wire_bytes: usize,
    pub node_count: usize,
    pub connection_count: usize,
    pub skipped_non_nodes: usize,
    pub stripped_local_paths: usize,
}

/// One portable node inside a [`SharedNodeGraph`].
#[derive(Clone, Debug, PartialEq)]
pub struct SharedNode {
    pub name: String,
    /// Position normalized relative to the graph's top-left capture origin `(0, 0)`.
    pub position: Vec2,
    /// Parent node index inside [`SharedNodeGraph::nodes`] (e.g. enclosing `NodeGroup`).
    pub parent: Option<usize>,
    pub payload: NodePayload,
    /// `(port_index, member_node_index)` for `NodeGroup` ports originally bound to a captured node.
    pub group_port_members: Vec<(usize, usize)>,
}

/// One internal wire inside a [`SharedNodeGraph`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedConnection {
    pub from_node: usize,
    pub from_socket: SocketKey,
    pub to_node: usize,
    pub to_socket: SocketKey,
}

/// Decoded or captured portable node graph ready for encoding or document import.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedNodeGraph {
    pub version: u8,
    pub nodes: Vec<SharedNode>,
    pub connections: Vec<SharedConnection>,
    pub bounds_size: Vec2,
}

impl SharedNodeGraph {
    /// Captures selected node objects (recursively expanding `NodeGroup` children) from `document`.
    pub fn capture(
        document: &Document,
        selection: &[ObjectId],
        options: ShareEncodeOptions,
    ) -> Result<(Self, usize, usize), ShareError> {
        let mut seen_selection = HashSet::new();
        let mut skipped_non_nodes = 0usize;
        let mut expanded = Vec::new();
        let mut expanded_set = HashSet::new();

        for &id in selection {
            if !seen_selection.insert(id) {
                continue;
            }
            let Some(payload) = document.object_payload(id) else {
                continue;
            };
            if matches!(payload, Payload::Node(_)) {
                if expanded_set.insert(id) {
                    expanded.push(id);
                }
            } else {
                skipped_non_nodes += 1;
            }
        }

        // Recursively expand NodeGroup children that are themselves nodes.
        let mut cursor = 0usize;
        while cursor < expanded.len() {
            let id = expanded[cursor];
            if is_node_group(document, id) {
                for child in document.children(id) {
                    if matches!(document.object_payload(child), Some(Payload::Node(_)))
                        && expanded_set.insert(child)
                    {
                        expanded.push(child);
                    }
                }
            }
            cursor += 1;
        }

        if expanded.is_empty() {
            return Err(ShareError::NoNodes);
        }
        if expanded.len() > MAX_SHARED_NODES {
            return Err(ShareError::TooManyNodes);
        }

        // Order deterministically back-to-front by document stack order.
        let ordered_ids: Vec<ObjectId> = document
            .stack_order()
            .into_iter()
            .filter(|id| expanded_set.contains(id))
            .collect();
        if ordered_ids.is_empty() {
            return Err(ShareError::NoNodes);
        }

        let mut id_to_idx = HashMap::with_capacity(ordered_ids.len());
        for (idx, &id) in ordered_ids.iter().enumerate() {
            id_to_idx.insert(id, idx);
        }

        // Normalize positions relative to the minimum x/y of captured nodes.
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        for &id in &ordered_ids {
            if let Some(obj) = document.object(id) {
                let pos = obj.transform().translation;
                if pos.x.is_finite() {
                    min_x = min_x.min(pos.x);
                }
                if pos.y.is_finite() {
                    min_y = min_y.min(pos.y);
                }
            }
        }
        if !min_x.is_finite() {
            min_x = 0.0;
        }
        if !min_y.is_finite() {
            min_y = 0.0;
        }

        let mut stripped_local_paths = 0usize;
        let mut nodes = Vec::with_capacity(ordered_ids.len());

        for &id in &ordered_ids {
            let Some(object) = document.object(id) else {
                continue;
            };
            let Some(Payload::Node(mut payload)) = document.object_payload(id) else {
                continue;
            };
            let raw_pos = object.transform().translation;
            let rel_x = if raw_pos.x.is_finite() {
                (raw_pos.x - min_x).round()
            } else {
                0.0
            };
            let rel_y = if raw_pos.y.is_finite() {
                (raw_pos.y - min_y).round()
            } else {
                0.0
            };
            let parent = object
                .parent()
                .and_then(|parent_id| id_to_idx.get(&parent_id).copied());

            let mut group_port_members = Vec::new();
            match &mut payload.params {
                NodeParams::ImageInput { source } => match ImageInputSource::parse(source) {
                    ImageInputSource::Canvas { .. } => {
                        source.clear();
                    }
                    ImageInputSource::Path(_) if !options.keep_local_paths => {
                        source.clear();
                        stripped_local_paths += 1;
                    }
                    _ => {}
                },
                NodeParams::Prompt { attachments, .. } => {
                    attachments.retain(|att| match att {
                        crate::data::PromptAttachment::CanvasObject { .. } => false,
                        crate::data::PromptAttachment::File { path } => {
                            if !options.keep_local_paths && !path.trim().is_empty() {
                                stripped_local_paths += 1;
                                false
                            } else {
                                true
                            }
                        }
                    });
                }
                NodeParams::ImageOutput(settings) => {
                    settings.auto_save_enabled = false;
                    settings.auto_save_path = None;
                }
                NodeParams::NodeGroup(data) => {
                    for (port_idx, port) in data.ports.iter_mut().enumerate() {
                        if !port.member_key.is_empty() {
                            if let Some(member_id) = document.object_by_key(&port.member_key)
                                && let Some(&member_idx) = id_to_idx.get(&member_id)
                            {
                                group_port_members.push((port_idx, member_idx));
                            }
                            port.member_key.clear();
                        }
                    }
                }
                _ => {}
            }
            payload.params.sanitize();

            nodes.push(SharedNode {
                name: object.name().to_string(),
                position: Vec2::new(rel_x, rel_y),
                parent,
                payload,
                group_port_members,
            });
        }

        let mut connections = Vec::new();
        for (_, conn) in document.iter_connections() {
            if let (Some(&from_node), Some(&to_node)) = (
                id_to_idx.get(&conn.from_object),
                id_to_idx.get(&conn.to_object),
            ) {
                connections.push(SharedConnection {
                    from_node,
                    from_socket: conn.from_socket,
                    to_node,
                    to_socket: conn.to_socket,
                });
            }
        }
        if connections.len() > MAX_SHARED_CONNECTIONS {
            return Err(ShareError::TooManyConnections);
        }
        connections.sort_by(|a, b| {
            (
                a.from_node,
                a.to_node,
                a.from_socket.as_str(),
                a.to_socket.as_str(),
            )
                .cmp(&(
                    b.from_node,
                    b.to_node,
                    b.from_socket.as_str(),
                    b.to_socket.as_str(),
                ))
        });

        let bounds_size = compute_graph_bounds_size(&nodes);
        Ok((
            Self {
                version: SHARE_VERSION_V1,
                nodes,
                connections,
                bounds_size,
            },
            skipped_non_nodes,
            stripped_local_paths,
        ))
    }

    /// Encodes this graph into a Base58 share code with adaptive compression and CRC32.
    pub fn encode(&self) -> Result<ShareEncodeOutput, ShareError> {
        self.encode_with_counts(0, 0)
    }

    fn encode_with_counts(
        &self,
        skipped_non_nodes: usize,
        stripped_local_paths: usize,
    ) -> Result<ShareEncodeOutput, ShareError> {
        if self.nodes.is_empty() {
            return Err(ShareError::NoNodes);
        }
        if self.nodes.len() > MAX_SHARED_NODES {
            return Err(ShareError::TooManyNodes);
        }
        if self.connections.len() > MAX_SHARED_CONNECTIONS {
            return Err(ShareError::TooManyConnections);
        }

        let wire = self.to_wire_v1()?;
        let raw = postcard::to_stdvec(&wire).map_err(|_| ShareError::DecodeFailed)?;
        let raw_bytes = raw.len();

        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
        encoder
            .write_all(&raw)
            .map_err(|_| ShareError::DecompressFailed)?;
        let compressed_bytes = encoder.finish().map_err(|_| ShareError::DecompressFailed)?;

        let (compressed, payload) = if compressed_bytes.len() < raw.len() {
            (true, compressed_bytes)
        } else {
            (false, raw)
        };

        let header = (SHARE_VERSION_V1 & 0x0F)
            | SCOPE_NODES_BITS
            | if compressed { FLAG_COMPRESSED } else { 0 };

        let mut frame = Vec::with_capacity(2 + payload.len() + 4);
        frame.push(SHARE_MAGIC);
        frame.push(header);
        frame.extend_from_slice(&payload);
        let crc = crc32fast::hash(&frame);
        frame.extend_from_slice(&crc.to_le_bytes());

        let wire_bytes = frame.len();
        let code = bs58::encode(&frame).into_string();
        if code.len() > MAX_SHARE_CODE_LEN {
            return Err(ShareError::CodeTooLong);
        }

        Ok(ShareEncodeOutput {
            code,
            version: SHARE_VERSION_V1,
            compressed,
            raw_bytes,
            wire_bytes,
            node_count: self.nodes.len(),
            connection_count: self.connections.len(),
            skipped_non_nodes,
            stripped_local_paths,
        })
    }

    fn to_wire_v1(&self) -> Result<WireNodeGraphV1, ShareError> {
        let mut nodes = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            let kind = node.payload.kind();
            let default_title = kind.default_title();
            let name = if node.name == default_title {
                None
            } else {
                Some(node.name.clone())
            };
            let parent = node
                .parent
                .map(|p| u32::try_from(p).map_err(|_| ShareError::TooManyNodes))
                .transpose()?;
            let is_default_layout = node.payload.width_locked
                && !node.payload.height_locked
                && (node.payload.width - kind.default_width()).abs() < 0.5
                && (node.payload.content_scale - 1.0).abs() < 1e-3;
            let layout = if is_default_layout {
                None
            } else {
                Some(WireNodeLayoutV1 {
                    width: if (node.payload.width - kind.default_width()).abs() >= 0.5 {
                        Some(node.payload.width)
                    } else {
                        None
                    },
                    height: if kind == NodeKind::ImageOutput && node.payload.height_locked {
                        Some(node.payload.height)
                    } else {
                        None
                    },
                    width_locked: node.payload.width_locked,
                    height_locked: node.payload.height_locked,
                    content_scale: node.payload.content_scale,
                })
            };

            let params = wire_params_from_node(&node.payload.params, &node.group_port_members)?;
            nodes.push(WireNodeV1 {
                dx: clamp_coord_i32(node.position.x),
                dy: clamp_coord_i32(node.position.y),
                name,
                parent,
                collapsed: node.payload.collapsed,
                layout,
                params,
            });
        }

        let mut connections = Vec::with_capacity(self.connections.len());
        for conn in &self.connections {
            connections.push(WireConnectionV1 {
                from_node: u32::try_from(conn.from_node).map_err(|_| ShareError::TooManyNodes)?,
                from_socket: WireSocketKeyV1::from_socket(conn.from_socket),
                to_node: u32::try_from(conn.to_node).map_err(|_| ShareError::TooManyNodes)?,
                to_socket: WireSocketKeyV1::from_socket(conn.to_socket),
            });
        }

        Ok(WireNodeGraphV1 { nodes, connections })
    }
}

/// Captures selected nodes from `document` and encodes them into a Base58 share code.
pub fn encode_nodes_share_code(
    document: &Document,
    selection: &[ObjectId],
    options: ShareEncodeOptions,
) -> Result<ShareEncodeOutput, ShareError> {
    let (graph, skipped_non_nodes, stripped_local_paths) =
        SharedNodeGraph::capture(document, selection, options)?;
    graph.encode_with_counts(skipped_non_nodes, stripped_local_paths)
}

/// Extracts a raw share-code token from a URL, hash fragment, query parameter, `duckx:` link, or plain text.
pub fn extract_share_code_candidate(input: &str) -> Option<&str> {
    let trimmed = trim_wrapping(input.trim());
    if trimmed.is_empty() {
        return None;
    }

    // 1. `duckx:` scheme variants (`duckx:<code>`, `duckx://share/<code>`, `duckx://node/<code>`)
    if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "duckx:") {
        let rest = rest.trim_start_matches('/');
        if let Some((_, hash)) = rest.split_once('#')
            && let Some(token) = extract_from_param_block(hash)
        {
            return Some(token);
        }
        if let Some((_, query)) = rest.split_once('?')
            && let Some(token) = extract_from_kv_params(query)
        {
            return Some(token);
        }
        let path_part = rest.split(['?', '#']).next().unwrap_or(rest);
        let segment = path_part
            .rsplit('/')
            .map(trim_wrapping)
            .find(|s| !s.is_empty())?;
        return valid_candidate_token(segment);
    }

    // 2. Named parameter in hash fragment (`#share=<code>` / `#code=<code>` / `#n=<code>`)
    if let Some((_, hash)) = trimmed.split_once('#')
        && hash.contains('=')
        && let Some(token) = extract_from_kv_params(hash)
    {
        return Some(token);
    }

    // 3. Query string (`?share=<code>` / `?code=<code>` / `?n=<code>`)
    if let Some((_, after_q)) = trimmed.split_once('?') {
        let query = after_q.split('#').next().unwrap_or(after_q);
        if let Some(token) = extract_from_kv_params(query) {
            return Some(token);
        }
    }

    // 4. Bare hash fragment (`#<code>` or `#/path/<code>`)
    if let Some((_, hash)) = trimmed.split_once('#')
        && let Some(token) = extract_from_param_block(hash)
    {
        return Some(token);
    }

    // 5. Full http(s) URL path tail (e.g. `https://poe.ninja/poe2/passive-skill-tree/4X1Maw...`)
    if strip_prefix_ignore_ascii_case(trimmed, "http://").is_some()
        || strip_prefix_ignore_ascii_case(trimmed, "https://").is_some()
    {
        let before_frag = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
        let segment = before_frag
            .rsplit('/')
            .map(trim_wrapping)
            .find(|s| !s.is_empty())?;
        return valid_candidate_token(segment);
    }

    // 6. Raw token (single non-whitespace token)
    valid_candidate_token(trimmed)
}

/// Decodes a Base58 share code (or URL/hash containing one) into a validated [`SharedNodeGraph`].
pub fn decode_node_share_code(input: &str) -> Result<SharedNodeGraph, ShareError> {
    let candidate = extract_share_code_candidate(input).ok_or(ShareError::InvalidFormat)?;
    if candidate.len() > MAX_SHARE_CODE_LEN {
        return Err(ShareError::CodeTooLong);
    }
    let frame = bs58::decode(candidate)
        .into_vec()
        .map_err(|_| ShareError::InvalidBase58)?;
    if frame.len() < 6 {
        return Err(ShareError::InvalidFormat);
    }
    if frame[0] != SHARE_MAGIC {
        return Err(ShareError::InvalidFormat);
    }

    let header = frame[1];
    let version = header & 0x0F;
    if version != SHARE_VERSION_V1 {
        return Err(ShareError::UnsupportedVersion(version));
    }
    let scope = (header & 0xE0) >> 5;
    if scope != 0 {
        return Err(ShareError::UnsupportedScope(scope));
    }
    let compressed = (header & FLAG_COMPRESSED) != 0;

    let split_idx = frame.len() - 4;
    let expected_crc = u32::from_le_bytes([
        frame[split_idx],
        frame[split_idx + 1],
        frame[split_idx + 2],
        frame[split_idx + 3],
    ]);
    let actual_crc = crc32fast::hash(&frame[..split_idx]);
    if expected_crc != actual_crc {
        return Err(ShareError::ChecksumMismatch);
    }

    let body = &frame[2..split_idx];
    let raw_bytes: Vec<u8> = if compressed {
        let decoder = DeflateDecoder::new(body);
        let mut bounded = decoder.take(MAX_DECOMPRESSED_BYTES as u64 + 1);
        let mut buf = Vec::new();
        bounded
            .read_to_end(&mut buf)
            .map_err(|_| ShareError::DecompressFailed)?;
        if buf.len() > MAX_DECOMPRESSED_BYTES {
            return Err(ShareError::PayloadTooLarge);
        }
        buf
    } else {
        if body.len() > MAX_DECOMPRESSED_BYTES {
            return Err(ShareError::PayloadTooLarge);
        }
        body.to_vec()
    };

    let wire: WireNodeGraphV1 =
        postcard::from_bytes(&raw_bytes).map_err(|_| ShareError::DecodeFailed)?;
    graph_from_wire_v1(wire)
}

/// Best-effort share-code decoder for clipboard paste auto-detection. Returns `None` for normal text/URLs.
pub fn try_decode_node_share_code(input: &str) -> Option<SharedNodeGraph> {
    decode_node_share_code(input).ok()
}

fn trim_wrapping(s: &str) -> &str {
    s.trim_matches(|c: char| matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '`'))
        .trim_end_matches('/')
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

fn valid_candidate_token(token: &str) -> Option<&str> {
    let token = trim_wrapping(token.trim());
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return None;
    }
    Some(token)
}

fn extract_from_kv_params(params: &str) -> Option<&str> {
    for pair in params.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let key = k.trim();
            if key.eq_ignore_ascii_case("share")
                || key.eq_ignore_ascii_case("code")
                || key.eq_ignore_ascii_case("n")
            {
                return valid_candidate_token(v);
            }
        }
    }
    None
}

fn extract_from_param_block(block: &str) -> Option<&str> {
    let block = block.trim();
    if block.contains('=') {
        return extract_from_kv_params(block);
    }
    let token = block
        .rsplit('/')
        .map(trim_wrapping)
        .find(|s| !s.is_empty())?;
    valid_candidate_token(token)
}

fn clamp_coord_i32(v: f32) -> i32 {
    if !v.is_finite() {
        0
    } else {
        v.round().clamp(-10_000_000.0, 10_000_000.0) as i32
    }
}

fn compute_graph_bounds_size(nodes: &[SharedNode]) -> Vec2 {
    let has_top_level = nodes.iter().any(|n| n.parent.is_none());
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for node in nodes {
        if has_top_level && node.parent.is_some() {
            continue;
        }
        let x0 = node.position.x;
        let y0 = node.position.y;
        let x1 = x0 + node.payload.width.max(1.0);
        let y1 = y0 + node.payload.height.max(1.0);
        min_x = min_x.min(x0);
        min_y = min_y.min(y0);
        max_x = max_x.max(x1);
        max_y = max_y.max(y1);
    }

    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        Vec2::new((max_x - min_x).max(0.0), (max_y - min_y).max(0.0))
    } else {
        Vec2::ZERO
    }
}

fn graph_from_wire_v1(wire: WireNodeGraphV1) -> Result<SharedNodeGraph, ShareError> {
    if wire.nodes.is_empty() {
        return Err(ShareError::InvalidGraph("empty node list"));
    }
    if wire.nodes.len() > MAX_SHARED_NODES {
        return Err(ShareError::TooManyNodes);
    }
    if wire.connections.len() > MAX_SHARED_CONNECTIONS {
        return Err(ShareError::TooManyConnections);
    }

    let count = wire.nodes.len();
    let mut nodes = Vec::with_capacity(count);
    for wn in wire.nodes {
        let parent = wn.parent.map(|p| p as usize);
        if let Some(p) = parent
            && p >= count
        {
            return Err(ShareError::InvalidGraph("parent index out of range"));
        }
        let (mut params, group_port_members) = wire_params_into_node(wn.params, count)?;
        // Never allow imported ImageOutput nodes to auto-save to arbitrary local paths.
        if let NodeParams::ImageOutput(settings) = &mut params {
            settings.auto_save_enabled = false;
            settings.auto_save_path = None;
        }
        params.sanitize();
        let mut payload = NodePayload::from_params(params, wn.collapsed);
        if let Some(layout) = wn.layout {
            apply_wire_layout(&mut payload, layout);
        }
        let name = wn
            .name
            .unwrap_or_else(|| payload.kind().default_title().to_string());
        nodes.push(SharedNode {
            name,
            position: Vec2::new(wn.dx as f32, wn.dy as f32),
            parent,
            payload,
            group_port_members,
        });
    }

    // Validate no parent cycles.
    for i in 0..count {
        let mut cur = nodes[i].parent;
        let mut steps = 0usize;
        while let Some(p) = cur {
            if p == i || steps > count {
                return Err(ShareError::InvalidGraph("parent cycle"));
            }
            steps += 1;
            cur = nodes[p].parent;
        }
    }

    let mut connections = Vec::with_capacity(wire.connections.len());
    for wc in wire.connections {
        let from_node = wc.from_node as usize;
        let to_node = wc.to_node as usize;
        if from_node >= count || to_node >= count {
            return Err(ShareError::InvalidGraph(
                "connection node index out of range",
            ));
        }
        if from_node == to_node {
            return Err(ShareError::InvalidGraph("self-connecting wire"));
        }
        let from_socket = wc.from_socket.into_socket()?;
        let to_socket = wc.to_socket.into_socket()?;
        connections.push(SharedConnection {
            from_node,
            from_socket,
            to_node,
            to_socket,
        });
    }

    let bounds_size = compute_graph_bounds_size(&nodes);
    Ok(SharedNodeGraph {
        version: SHARE_VERSION_V1,
        nodes,
        connections,
        bounds_size,
    })
}

fn apply_wire_layout(node: &mut NodePayload, layout: WireNodeLayoutV1) {
    let min_width = node.kind().default_width();
    if let Some(width) = layout.width {
        node.width = if width.is_finite() {
            width.clamp(min_width, NodePayload::MAX_WIDTH)
        } else {
            min_width
        };
    }
    node.width_locked = layout.width_locked;
    if node.kind() == NodeKind::ImageOutput
        && layout.height_locked
        && let Some(height) = layout.height
    {
        let min_height = NodePayload::computed_height(&node.params, node.collapsed);
        node.height = if height.is_finite() {
            height.clamp(min_height, NodePayload::MAX_HEIGHT)
        } else {
            min_height
        };
        node.height_locked = true;
    } else {
        node.height_locked = false;
    }
    if layout.content_scale.is_finite() {
        node.content_scale = layout.content_scale.clamp(
            NodePayload::MIN_CONTENT_SCALE,
            NodePayload::MAX_CONTENT_SCALE,
        );
    }
}

// ---------------------------------------------------------------------------
// Frozen v1 binary wire schema (postcard)
// ---------------------------------------------------------------------------

/// Frozen index table of built-in [`SocketKey`] constants for v1 binary serialization.
/// Append-only across minor revisions; never reorder or remove entries.
const BUILTIN_SOCKETS_V1: &[SocketKey] = &[
    SocketKey::IMAGE,
    SocketKey::IMAGE_A,
    SocketKey::IMAGE_B,
    SocketKey::WIDTH,
    SocketKey::HEIGHT,
    SocketKey::OUT_W,
    SocketKey::OUT_H,
    SocketKey::NAME,
    SocketKey::TEXT,
    SocketKey::PATH,
    SocketKey::COLOR,
    SocketKey::FILL,
    SocketKey::STROKE,
    SocketKey::AMOUNT,
    SocketKey::IN_BLACK,
    SocketKey::IN_WHITE,
    SocketKey::GAMMA,
    SocketKey::OUT_BLACK,
    SocketKey::OUT_WHITE,
    SocketKey::VALUE,
    SocketKey::A,
    SocketKey::B,
    SocketKey::RESULT,
    SocketKey::R,
    SocketKey::G,
    SocketKey::BL,
    SocketKey::ALPHA,
    SocketKey::HUE,
    SocketKey::SATURATION,
    SocketKey::LIGHTNESS,
    SocketKey::THRESHOLD,
    SocketKey::RADIUS,
    SocketKey::DEPTH,
    SocketKey::FOCUS,
    SocketKey::SIZE,
    SocketKey::VECTOR,
    SocketKey::X,
    SocketKey::Y,
    SocketKey::OPACITY,
    SocketKey::FACTOR,
    SocketKey::VALUES,
    SocketKey::SUM,
    SocketKey::INPUT,
    SocketKey::ROTATION,
    SocketKey::SCALE,
    SocketKey::UNIT,
    SocketKey::PPI,
    SocketKey::BACKGROUND,
    SocketKey::PIXELS,
    SocketKey::RGB,
    SocketKey::BW,
    SocketKey::SIMILARITY,
    SocketKey::SMOOTHNESS,
    SocketKey::SPILL,
    SocketKey::CLIP_BLACK,
    SocketKey::CLIP_WHITE,
    SocketKey::CHOKE,
    SocketKey::FEATHER,
    SocketKey::INVERT_MATTE,
    SocketKey::OBJECT,
    SocketKey::CUSTOM_0,
    SocketKey::CUSTOM_1,
    SocketKey::CUSTOM_2,
    SocketKey::CUSTOM_3,
    SocketKey::CUSTOM_4,
    SocketKey::CUSTOM_5,
    SocketKey::CUSTOM_6,
    SocketKey::CUSTOM_7,
    SocketKey::LAYER_1,
    SocketKey::LAYER_2,
    SocketKey::LAYER_3,
    SocketKey::LAYER_4,
    SocketKey::LAYER_5,
    SocketKey::LAYER_6,
    SocketKey::LAYER_7,
    SocketKey::OPACITY_1,
    SocketKey::OPACITY_2,
    SocketKey::OPACITY_3,
    SocketKey::OPACITY_4,
    SocketKey::OPACITY_5,
    SocketKey::OPACITY_6,
    SocketKey::OPACITY_7,
    SocketKey::OPACITY_0,
    SocketKey::DECIMALS,
    SocketKey::FALLBACK,
    SocketKey::VALID,
    SocketKey::TEXTS,
    SocketKey::DELIMITER,
    SocketKey::TEMPLATE,
    SocketKey::D,
    SocketKey::E,
    SocketKey::F,
    SocketKey::H,
    SocketKey::FIND,
    SocketKey::REPLACE,
    SocketKey::COUNT,
    SocketKey::START,
    SocketKey::LENGTH,
    SocketKey::INDEX,
    SocketKey::PATTERN,
    SocketKey::FOUND,
    SocketKey::CHARS,
    SocketKey::WORDS,
    SocketKey::LINES,
    SocketKey::EMPTY,
    SocketKey::ARTBOARD,
];

#[derive(Serialize, Deserialize)]
struct WireNodeGraphV1 {
    nodes: Vec<WireNodeV1>,
    connections: Vec<WireConnectionV1>,
}

#[derive(Serialize, Deserialize)]
struct WireNodeV1 {
    dx: i32,
    dy: i32,
    name: Option<String>,
    parent: Option<u32>,
    collapsed: bool,
    layout: Option<WireNodeLayoutV1>,
    params: WireNodeParamsV1,
}

#[derive(Serialize, Deserialize)]
struct WireNodeLayoutV1 {
    width: Option<f32>,
    height: Option<f32>,
    width_locked: bool,
    height_locked: bool,
    content_scale: f32,
}

#[derive(Serialize, Deserialize)]
enum WireSocketKeyV1 {
    BuiltIn(u8),
    Custom(String),
}

impl WireSocketKeyV1 {
    fn from_socket(key: SocketKey) -> Self {
        if let Some(idx) = BUILTIN_SOCKETS_V1.iter().position(|&k| k == key)
            && let Ok(byte) = u8::try_from(idx)
        {
            return Self::BuiltIn(byte);
        }
        Self::Custom(key.as_str().to_string())
    }

    fn into_socket(self) -> Result<SocketKey, ShareError> {
        match self {
            Self::BuiltIn(idx) => BUILTIN_SOCKETS_V1
                .get(idx as usize)
                .copied()
                .ok_or(ShareError::InvalidGraph("unknown built-in socket index")),
            Self::Custom(name) => SocketKey::intern(&name)
                .ok_or(ShareError::InvalidGraph("invalid custom socket key")),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct WireConnectionV1 {
    from_node: u32,
    from_socket: WireSocketKeyV1,
    to_node: u32,
    to_socket: WireSocketKeyV1,
}

#[derive(Serialize, Deserialize)]
enum WireSocketTypeV1 {
    Number,
    Text,
    Color,
    Image,
    Vec2,
    Bool,
    Path,
    Style,
    Object,
    Any,
    Handle,
}

impl From<SocketType> for WireSocketTypeV1 {
    fn from(value: SocketType) -> Self {
        match value {
            SocketType::Number => Self::Number,
            SocketType::Text => Self::Text,
            SocketType::Color => Self::Color,
            SocketType::Image => Self::Image,
            SocketType::Vec2 => Self::Vec2,
            SocketType::Bool => Self::Bool,
            SocketType::Path => Self::Path,
            SocketType::Style => Self::Style,
            SocketType::Object => Self::Object,
            SocketType::Handle => Self::Handle,
            SocketType::Any => Self::Any,
        }
    }
}

impl From<WireSocketTypeV1> for SocketType {
    fn from(value: WireSocketTypeV1) -> Self {
        match value {
            WireSocketTypeV1::Number => Self::Number,
            WireSocketTypeV1::Text => Self::Text,
            WireSocketTypeV1::Color => Self::Color,
            WireSocketTypeV1::Image => Self::Image,
            WireSocketTypeV1::Vec2 => Self::Vec2,
            WireSocketTypeV1::Bool => Self::Bool,
            WireSocketTypeV1::Path => Self::Path,
            WireSocketTypeV1::Style => Self::Style,
            WireSocketTypeV1::Object => Self::Object,
            WireSocketTypeV1::Handle => Self::Handle,
            WireSocketTypeV1::Any => Self::Any,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireSocketDirV1 {
    In,
    Out,
}

impl From<SocketDir> for WireSocketDirV1 {
    fn from(value: SocketDir) -> Self {
        match value {
            SocketDir::In => Self::In,
            SocketDir::Out => Self::Out,
        }
    }
}

impl From<WireSocketDirV1> for SocketDir {
    fn from(value: WireSocketDirV1) -> Self {
        match value {
            WireSocketDirV1::In => Self::In,
            WireSocketDirV1::Out => Self::Out,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireMathOpV1 {
    Add,
    Sub,
    Mul,
    Div,
}

impl TryFrom<MathOp> for WireMathOpV1 {
    type Error = ();
    fn try_from(value: MathOp) -> Result<Self, Self::Error> {
        match value {
            MathOp::Add => Ok(Self::Add),
            MathOp::Sub => Ok(Self::Sub),
            MathOp::Mul => Ok(Self::Mul),
            MathOp::Div => Ok(Self::Div),
            _ => Err(()),
        }
    }
}

impl From<WireMathOpV1> for MathOp {
    fn from(value: WireMathOpV1) -> Self {
        match value {
            WireMathOpV1::Add => Self::Add,
            WireMathOpV1::Sub => Self::Sub,
            WireMathOpV1::Mul => Self::Mul,
            WireMathOpV1::Div => Self::Div,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WirePreviewResolutionV1 {
    Percent(u8),
    LongEdge(u32),
}

#[derive(Serialize, Deserialize)]
enum WireOutputImageFormatV1 {
    Png,
    Jpeg,
    Tiff,
    Exr,
    WebP,
    Bmp,
    Tga,
    Qoi,
    Hdr,
    Pnm,
}

impl From<OutputImageFormat> for WireOutputImageFormatV1 {
    fn from(value: OutputImageFormat) -> Self {
        match value {
            OutputImageFormat::Png => Self::Png,
            OutputImageFormat::Jpeg => Self::Jpeg,
            OutputImageFormat::Tiff => Self::Tiff,
            OutputImageFormat::Exr => Self::Exr,
            OutputImageFormat::WebP => Self::WebP,
            OutputImageFormat::Bmp => Self::Bmp,
            OutputImageFormat::Tga => Self::Tga,
            OutputImageFormat::Qoi => Self::Qoi,
            OutputImageFormat::Hdr => Self::Hdr,
            OutputImageFormat::Pnm => Self::Pnm,
        }
    }
}

impl From<WireOutputImageFormatV1> for OutputImageFormat {
    fn from(value: WireOutputImageFormatV1) -> Self {
        match value {
            WireOutputImageFormatV1::Png => Self::Png,
            WireOutputImageFormatV1::Jpeg => Self::Jpeg,
            WireOutputImageFormatV1::Tiff => Self::Tiff,
            WireOutputImageFormatV1::Exr => Self::Exr,
            WireOutputImageFormatV1::WebP => Self::WebP,
            WireOutputImageFormatV1::Bmp => Self::Bmp,
            WireOutputImageFormatV1::Tga => Self::Tga,
            WireOutputImageFormatV1::Qoi => Self::Qoi,
            WireOutputImageFormatV1::Hdr => Self::Hdr,
            WireOutputImageFormatV1::Pnm => Self::Pnm,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireBlankUnitV1 {
    Pixels,
    Inches,
    Centimeters,
}

impl From<BlankUnit> for WireBlankUnitV1 {
    fn from(value: BlankUnit) -> Self {
        match value {
            BlankUnit::Pixels => Self::Pixels,
            BlankUnit::Inches => Self::Inches,
            BlankUnit::Centimeters => Self::Centimeters,
        }
    }
}

impl From<WireBlankUnitV1> for BlankUnit {
    fn from(value: WireBlankUnitV1) -> Self {
        match value {
            WireBlankUnitV1::Pixels => Self::Pixels,
            WireBlankUnitV1::Inches => Self::Inches,
            WireBlankUnitV1::Centimeters => Self::Centimeters,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireBlankBackgroundV1 {
    White,
    Black,
    Custom,
    Gradient,
    Transparent,
}

impl From<BlankBackground> for WireBlankBackgroundV1 {
    fn from(value: BlankBackground) -> Self {
        match value {
            BlankBackground::White => Self::White,
            BlankBackground::Black => Self::Black,
            BlankBackground::Custom => Self::Custom,
            BlankBackground::Gradient => Self::Gradient,
            BlankBackground::Transparent => Self::Transparent,
        }
    }
}

impl From<WireBlankBackgroundV1> for BlankBackground {
    fn from(value: WireBlankBackgroundV1) -> Self {
        match value {
            WireBlankBackgroundV1::White => Self::White,
            WireBlankBackgroundV1::Black => Self::Black,
            WireBlankBackgroundV1::Custom => Self::Custom,
            WireBlankBackgroundV1::Gradient => Self::Gradient,
            WireBlankBackgroundV1::Transparent => Self::Transparent,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct WireColorRampStopV1 {
    position: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct WireBlankGradientStopV1 {
    position: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

#[derive(Serialize, Deserialize)]
struct WireBlankGradientV1 {
    angle: f32,
    stops: Vec<WireBlankGradientStopV1>,
}

#[derive(Serialize, Deserialize)]
enum WireChannelModeV1 {
    Separate,
    Combine,
}

#[derive(Serialize, Deserialize)]
enum WireFilterModeV1 {
    GaussianBlur,
    BoxBlur,
    Sharpen,
    Emboss,
    Sobel,
    Laplace,
    EdgeDetect,
    HighPass,
    Maximum,
    Minimum,
}

impl From<FilterMode> for WireFilterModeV1 {
    fn from(value: FilterMode) -> Self {
        match value {
            FilterMode::GaussianBlur => Self::GaussianBlur,
            FilterMode::BoxBlur => Self::BoxBlur,
            FilterMode::Sharpen => Self::Sharpen,
            FilterMode::Emboss => Self::Emboss,
            FilterMode::Sobel => Self::Sobel,
            FilterMode::Laplace => Self::Laplace,
            FilterMode::EdgeDetect => Self::EdgeDetect,
            FilterMode::HighPass => Self::HighPass,
            FilterMode::Maximum => Self::Maximum,
            FilterMode::Minimum => Self::Minimum,
        }
    }
}

impl From<WireFilterModeV1> for FilterMode {
    fn from(value: WireFilterModeV1) -> Self {
        match value {
            WireFilterModeV1::GaussianBlur => Self::GaussianBlur,
            WireFilterModeV1::BoxBlur => Self::BoxBlur,
            WireFilterModeV1::Sharpen => Self::Sharpen,
            WireFilterModeV1::Emboss => Self::Emboss,
            WireFilterModeV1::Sobel => Self::Sobel,
            WireFilterModeV1::Laplace => Self::Laplace,
            WireFilterModeV1::EdgeDetect => Self::EdgeDetect,
            WireFilterModeV1::HighPass => Self::HighPass,
            WireFilterModeV1::Maximum => Self::Maximum,
            WireFilterModeV1::Minimum => Self::Minimum,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireResizeFilterV1 {
    Nearest,
    Triangle,
    CatmullRom,
    Gaussian,
    Lanczos3,
}

impl From<ResizeFilter> for WireResizeFilterV1 {
    fn from(value: ResizeFilter) -> Self {
        match value {
            ResizeFilter::Nearest => Self::Nearest,
            ResizeFilter::Triangle => Self::Triangle,
            ResizeFilter::CatmullRom => Self::CatmullRom,
            ResizeFilter::Gaussian => Self::Gaussian,
            ResizeFilter::Lanczos3 => Self::Lanczos3,
        }
    }
}

impl From<WireResizeFilterV1> for ResizeFilter {
    fn from(value: WireResizeFilterV1) -> Self {
        match value {
            WireResizeFilterV1::Nearest => Self::Nearest,
            WireResizeFilterV1::Triangle => Self::Triangle,
            WireResizeFilterV1::CatmullRom => Self::CatmullRom,
            WireResizeFilterV1::Gaussian => Self::Gaussian,
            WireResizeFilterV1::Lanczos3 => Self::Lanczos3,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireResizeFitV1 {
    Pixels,
    Scale,
    LongEdge,
}

impl From<ResizeFit> for WireResizeFitV1 {
    fn from(value: ResizeFit) -> Self {
        match value {
            ResizeFit::Pixels => Self::Pixels,
            ResizeFit::Scale => Self::Scale,
            ResizeFit::LongEdge => Self::LongEdge,
        }
    }
}

impl From<WireResizeFitV1> for ResizeFit {
    fn from(value: WireResizeFitV1) -> Self {
        match value {
            WireResizeFitV1::Pixels => Self::Pixels,
            WireResizeFitV1::Scale => Self::Scale,
            WireResizeFitV1::LongEdge => Self::LongEdge,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireBlendModeV1 {
    // Existing variants MUST remain at indices 0..=5 for postcard compatibility.
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    // Extended blend modes (indices 6..=30).
    Dissolve,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    ColorDodge,
    LinearDodge,
    LighterColor,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
    Reflect,
    Glow,
    Negation,
    Xor,
}

impl From<BlendMode> for WireBlendModeV1 {
    fn from(value: BlendMode) -> Self {
        match value {
            BlendMode::Normal => Self::Normal,
            BlendMode::Multiply => Self::Multiply,
            BlendMode::Screen => Self::Screen,
            BlendMode::Overlay => Self::Overlay,
            BlendMode::Darken => Self::Darken,
            BlendMode::Lighten => Self::Lighten,
            BlendMode::Dissolve => Self::Dissolve,
            BlendMode::ColorBurn => Self::ColorBurn,
            BlendMode::LinearBurn => Self::LinearBurn,
            BlendMode::DarkerColor => Self::DarkerColor,
            BlendMode::ColorDodge => Self::ColorDodge,
            BlendMode::LinearDodge => Self::LinearDodge,
            BlendMode::LighterColor => Self::LighterColor,
            BlendMode::SoftLight => Self::SoftLight,
            BlendMode::HardLight => Self::HardLight,
            BlendMode::VividLight => Self::VividLight,
            BlendMode::LinearLight => Self::LinearLight,
            BlendMode::PinLight => Self::PinLight,
            BlendMode::HardMix => Self::HardMix,
            BlendMode::Difference => Self::Difference,
            BlendMode::Exclusion => Self::Exclusion,
            BlendMode::Subtract => Self::Subtract,
            BlendMode::Divide => Self::Divide,
            BlendMode::Hue => Self::Hue,
            BlendMode::Saturation => Self::Saturation,
            BlendMode::Color => Self::Color,
            BlendMode::Luminosity => Self::Luminosity,
            BlendMode::Reflect => Self::Reflect,
            BlendMode::Glow => Self::Glow,
            BlendMode::Negation => Self::Negation,
            BlendMode::Xor => Self::Xor,
        }
    }
}

impl From<WireBlendModeV1> for BlendMode {
    fn from(value: WireBlendModeV1) -> Self {
        match value {
            WireBlendModeV1::Normal => Self::Normal,
            WireBlendModeV1::Multiply => Self::Multiply,
            WireBlendModeV1::Screen => Self::Screen,
            WireBlendModeV1::Overlay => Self::Overlay,
            WireBlendModeV1::Darken => Self::Darken,
            WireBlendModeV1::Lighten => Self::Lighten,
            WireBlendModeV1::Dissolve => Self::Dissolve,
            WireBlendModeV1::ColorBurn => Self::ColorBurn,
            WireBlendModeV1::LinearBurn => Self::LinearBurn,
            WireBlendModeV1::DarkerColor => Self::DarkerColor,
            WireBlendModeV1::ColorDodge => Self::ColorDodge,
            WireBlendModeV1::LinearDodge => Self::LinearDodge,
            WireBlendModeV1::LighterColor => Self::LighterColor,
            WireBlendModeV1::SoftLight => Self::SoftLight,
            WireBlendModeV1::HardLight => Self::HardLight,
            WireBlendModeV1::VividLight => Self::VividLight,
            WireBlendModeV1::LinearLight => Self::LinearLight,
            WireBlendModeV1::PinLight => Self::PinLight,
            WireBlendModeV1::HardMix => Self::HardMix,
            WireBlendModeV1::Difference => Self::Difference,
            WireBlendModeV1::Exclusion => Self::Exclusion,
            WireBlendModeV1::Subtract => Self::Subtract,
            WireBlendModeV1::Divide => Self::Divide,
            WireBlendModeV1::Hue => Self::Hue,
            WireBlendModeV1::Saturation => Self::Saturation,
            WireBlendModeV1::Color => Self::Color,
            WireBlendModeV1::Luminosity => Self::Luminosity,
            WireBlendModeV1::Reflect => Self::Reflect,
            WireBlendModeV1::Glow => Self::Glow,
            WireBlendModeV1::Negation => Self::Negation,
            WireBlendModeV1::Xor => Self::Xor,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireBokehShapeV1 {
    Circle,
    Disc,
    Blades,
}

impl From<BokehShape> for WireBokehShapeV1 {
    fn from(value: BokehShape) -> Self {
        match value {
            BokehShape::Circle => Self::Circle,
            BokehShape::Disc => Self::Disc,
            BokehShape::Blades => Self::Blades,
        }
    }
}

impl From<WireBokehShapeV1> for BokehShape {
    fn from(value: WireBokehShapeV1) -> Self {
        match value {
            WireBokehShapeV1::Circle => Self::Circle,
            WireBokehShapeV1::Disc => Self::Disc,
            WireBokehShapeV1::Blades => Self::Blades,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireAxialFringeV1 {
    RedBlue,
    BlueYellow,
    GreenPurple,
}

impl From<AxialFringe> for WireAxialFringeV1 {
    fn from(value: AxialFringe) -> Self {
        match value {
            AxialFringe::RedBlue => Self::RedBlue,
            AxialFringe::BlueYellow => Self::BlueYellow,
            AxialFringe::GreenPurple => Self::GreenPurple,
        }
    }
}

impl From<WireAxialFringeV1> for AxialFringe {
    fn from(value: WireAxialFringeV1) -> Self {
        match value {
            WireAxialFringeV1::RedBlue => Self::RedBlue,
            WireAxialFringeV1::BlueYellow => Self::BlueYellow,
            WireAxialFringeV1::GreenPurple => Self::GreenPurple,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct WireLensEffectsV1 {
    catseye: f32,
    astigmatism: f32,
    barndoors: f32,
    axial: f32,
    axial_colors: WireAxialFringeV1,
    eclipsed: bool,
}

#[derive(Serialize, Deserialize)]
enum WireVectorXyModeV1 {
    Separate,
    Combine,
}

#[derive(Serialize, Deserialize)]
enum WireLogicOpV1 {
    And,
    Or,
    Xor,
    Nand,
    Not,
    Nor,
    Xnor,
    Imply,
    Nimply,
}

impl From<LogicOp> for WireLogicOpV1 {
    fn from(value: LogicOp) -> Self {
        match value {
            LogicOp::And => Self::And,
            LogicOp::Or => Self::Or,
            LogicOp::Xor => Self::Xor,
            LogicOp::Nand => Self::Nand,
            LogicOp::Not => Self::Not,
            LogicOp::Nor => Self::Nor,
            LogicOp::Xnor => Self::Xnor,
            LogicOp::Imply => Self::Imply,
            LogicOp::Nimply => Self::Nimply,
        }
    }
}

impl From<WireLogicOpV1> for LogicOp {
    fn from(value: WireLogicOpV1) -> Self {
        match value {
            WireLogicOpV1::And => Self::And,
            WireLogicOpV1::Or => Self::Or,
            WireLogicOpV1::Xor => Self::Xor,
            WireLogicOpV1::Nand => Self::Nand,
            WireLogicOpV1::Not => Self::Not,
            WireLogicOpV1::Nor => Self::Nor,
            WireLogicOpV1::Xnor => Self::Xnor,
            WireLogicOpV1::Imply => Self::Imply,
            WireLogicOpV1::Nimply => Self::Nimply,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireCompareDataTypeV1 {
    Number,
    Vec2,
    Color,
    Text,
}

impl From<CompareDataType> for WireCompareDataTypeV1 {
    fn from(v: CompareDataType) -> Self {
        match v {
            CompareDataType::Number => Self::Number,
            CompareDataType::Vec2 => Self::Vec2,
            CompareDataType::Color => Self::Color,
            CompareDataType::Text => Self::Text,
        }
    }
}

impl From<WireCompareDataTypeV1> for CompareDataType {
    fn from(v: WireCompareDataTypeV1) -> Self {
        match v {
            WireCompareDataTypeV1::Number => Self::Number,
            WireCompareDataTypeV1::Vec2 => Self::Vec2,
            WireCompareDataTypeV1::Color => Self::Color,
            WireCompareDataTypeV1::Text => Self::Text,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireCompareOpV1 {
    LessThan,
    LessEqual,
    GreaterThan,
    GreaterEqual,
    Equal,
    NotEqual,
}

impl From<CompareOp> for WireCompareOpV1 {
    fn from(v: CompareOp) -> Self {
        match v {
            CompareOp::LessThan => Self::LessThan,
            CompareOp::LessEqual => Self::LessEqual,
            CompareOp::GreaterThan => Self::GreaterThan,
            CompareOp::GreaterEqual => Self::GreaterEqual,
            CompareOp::Equal => Self::Equal,
            CompareOp::NotEqual => Self::NotEqual,
        }
    }
}

impl From<WireCompareOpV1> for CompareOp {
    fn from(v: WireCompareOpV1) -> Self {
        match v {
            WireCompareOpV1::LessThan => Self::LessThan,
            WireCompareOpV1::LessEqual => Self::LessEqual,
            WireCompareOpV1::GreaterThan => Self::GreaterThan,
            WireCompareOpV1::GreaterEqual => Self::GreaterEqual,
            WireCompareOpV1::Equal => Self::Equal,
            WireCompareOpV1::NotEqual => Self::NotEqual,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireCompareVecModeV1 {
    ElementWise,
    Length,
    Average,
}

impl From<CompareVecMode> for WireCompareVecModeV1 {
    fn from(v: CompareVecMode) -> Self {
        match v {
            CompareVecMode::ElementWise => Self::ElementWise,
            CompareVecMode::Length => Self::Length,
            CompareVecMode::Average => Self::Average,
        }
    }
}

impl From<WireCompareVecModeV1> for CompareVecMode {
    fn from(v: WireCompareVecModeV1) -> Self {
        match v {
            WireCompareVecModeV1::ElementWise => Self::ElementWise,
            WireCompareVecModeV1::Length => Self::Length,
            WireCompareVecModeV1::Average => Self::Average,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WireGroupPortValueV1 {
    None,
    Number(f32),
    Bool(bool),
    Text(String),
    Color([f32; 4]),
    Vec2([f32; 2]),
}

impl From<&GroupPortValue> for WireGroupPortValueV1 {
    fn from(value: &GroupPortValue) -> Self {
        match value {
            GroupPortValue::None => Self::None,
            GroupPortValue::Number(v) => Self::Number(*v),
            GroupPortValue::Bool(b) => Self::Bool(*b),
            GroupPortValue::Text(s) => Self::Text(s.clone()),
            GroupPortValue::Color(c) => Self::Color(*c),
            GroupPortValue::Vec2(v) => Self::Vec2(*v),
        }
    }
}

impl From<WireGroupPortValueV1> for GroupPortValue {
    fn from(value: WireGroupPortValueV1) -> Self {
        match value {
            WireGroupPortValueV1::None => Self::None,
            WireGroupPortValueV1::Number(v) => Self::Number(v),
            WireGroupPortValueV1::Bool(b) => Self::Bool(b),
            WireGroupPortValueV1::Text(s) => Self::Text(s),
            WireGroupPortValueV1::Color(c) => Self::Color(c),
            WireGroupPortValueV1::Vec2(v) => Self::Vec2(v),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct WireGroupPortNumberConfigV1 {
    min: f32,
    max: f32,
    step: f32,
    precision: u8,
    unit: String,
    slider: bool,
    integer: bool,
    mask: bool,
}

#[derive(Serialize, Deserialize)]
struct WireGroupPortV1 {
    key: WireSocketKeyV1,
    label: String,
    ty: WireSocketTypeV1,
    dir: WireSocketDirV1,
    member_node: Option<u32>,
    socket: Option<WireSocketKeyV1>,
    description: String,
    default_value: WireGroupPortValueV1,
    number: Option<WireGroupPortNumberConfigV1>,
}

#[derive(Serialize, Deserialize)]
struct WireNodeGroupDataV1 {
    next_index: u32,
    ports: Vec<WireGroupPortV1>,
}

#[derive(Serialize, Deserialize)]
struct WireBlendLayerV1 {
    name: String,
    mode: WireBlendModeV1,
    opacity: f32,
    visible: bool,
    collapsed: bool,
}

#[derive(Serialize, Deserialize)]
enum WireNodeParamsV1 {
    Invert {
        amount: f32,
    },
    Levels {
        in_black: f32,
        in_white: f32,
        gamma: f32,
        out_black: f32,
        out_white: f32,
    },
    ImageOutput {
        auto_enabled: bool,
        auto_delay_ms: u32,
        preview: WirePreviewResolutionV1,
        format: WireOutputImageFormatV1,
    },
    Value {
        value: f32,
    },
    Math {
        op: WireMathOpV1,
        a: f32,
        b: f32,
    },
    Output,
    ImageInput {
        source: String,
    },
    Blank {
        width: f32,
        height: f32,
        unit: WireBlankUnitV1,
        ppi: f32,
        background: WireBlankBackgroundV1,
        r: f32,
        g: f32,
        b: f32,
        gradient: Option<WireBlankGradientV1>,
    },
    Color {
        r: f32,
        g: f32,
        b: f32,
        a: f32,
        #[serde(default)]
        is_gradient: bool,
        #[serde(default)]
        gradient: Option<WireBlankGradientV1>,
    },
    ColorRamp {
        color_mode: String,
        interpolation: String,
        hue_interpolation: String,
        factor: f32,
        stops: Vec<WireColorRampStopV1>,
    },
    Channels {
        mode: WireChannelModeV1,
        custom_channels: Vec<String>,
    },
    Hsl {
        hue: f32,
        saturation: f32,
        lightness: f32,
    },
    Threshold {
        threshold: f32,
    },
    ImageToAscii {
        charset: String,
        #[serde(default)]
        custom_chars: String,
        dither: String,
        width: usize,
        #[serde(default)]
        height: Option<usize>,
        brightness: f32,
        contrast: f32,
        invert: bool,
        threshold: f32,
        cell_aspect: f32,
        resize_board: bool,
    },
    ChromaKey {
        key_r: f32,
        key_g: f32,
        key_b: f32,
        similarity: f32,
        smoothness: f32,
        spill: f32,
        clip_black: f32,
        clip_white: f32,
        choke: f32,
        feather: f32,
        invert_matte: bool,
    },
    Filters {
        filter: WireFilterModeV1,
        radius: f32,
    },
    ResizeImage {
        filter: WireResizeFilterV1,
        fit: WireResizeFitV1,
        width: u32,
        height: u32,
        scale: f32,
        long_edge: u32,
        lock_ratio: bool,
    },
    BlendingEffect {
        mode: WireBlendModeV1,
        opacity: f32,
    },
    Mix {
        factor: f32,
    },
    Transform {
        x: f32,
        y: f32,
        rotation: f32,
        scale: f32,
    },
    DepthOfField {
        bokeh: WireBokehShapeV1,
        blades: u8,
        bokeh_rotation: f32,
        bokeh_roundness: f32,
        focus: f32,
        range: f32,
        size: f32,
        max_size: Option<f32>,
        lens: Option<WireLensEffectsV1>,
    },
    VectorXy {
        mode: WireVectorXyModeV1,
        x: f32,
        y: f32,
    },
    Sum,
    Logic {
        op: WireLogicOpV1,
        a: bool,
        b: bool,
    },
    NodeGroup(WireNodeGroupDataV1),
    GroupInput,
    GroupOutput,
    CreateOutline {
        split_by_color: bool,
    },
    FillStroke {
        fill_r: f32,
        fill_g: f32,
        fill_b: f32,
        fill_a: f32,
        fill_on: bool,
        stroke_r: f32,
        stroke_g: f32,
        stroke_b: f32,
        stroke_a: f32,
        stroke_width: f32,
    },
    Rasterize {
        scale: f32,
    },
    PhotoJson {
        kind: String,
        json: String,
    },
    Custom {
        json: String,
    },
    BlendLayers {
        layers: Vec<WireBlendLayerV1>,
    },
    Noise {
        dimension: String,
        z: f32,
        kind: String,
        fractal: String,
        seed: u32,
        scale: f32,
        offset_x: f32,
        offset_y: f32,
        tileable: bool,
        octaves: u8,
        lacunarity: f32,
        persistence: f32,
        metric: String,
        worley_feature: String,
        jitter: f32,
        warp_strength: f32,
        warp_scale: f32,
        contrast: f32,
        brightness: f32,
        invert: bool,
        color_mode: String,
        color_a: [u8; 4],
        color_b: [u8; 4],
        width: u32,
        height: u32,
    },
    Tile {
        size_mode: String,
        columns: u32,
        rows: u32,
        mirror_x: bool,
        mirror_y: bool,
        offset_x: f32,
        offset_y: f32,
    },
    MathExt {
        op: String,
        a: f32,
        b: f32,
        c: f32,
        clamp: bool,
    },
    VectorMath {
        op: String,
        space: String,
        a: [f32; 3],
        b: [f32; 3],
        c: [f32; 3],
        scale: f32,
    },
    MapRange {
        interpolation: String,
        clamp: bool,
        value: f32,
        from_min: f32,
        from_max: f32,
        to_min: f32,
        to_max: f32,
        steps: f32,
    },
    Clamp {
        mode: String,
        value: f32,
        min: f32,
        max: f32,
    },
    Boolean {
        value: bool,
    },
    Prompt {
        text: String,
    },
    Ai {
        prompt: String,
        system_prompt: String,
        provider_id: String,
        model: String,
        output_mode: String,
        file_path: String,
    },
    Compare {
        data_type: WireCompareDataTypeV1,
        op: WireCompareOpV1,
        vec_mode: WireCompareVecModeV1,
        epsilon: f32,
        a_num: f32,
        b_num: f32,
        a_vec: [f32; 2],
        b_vec: [f32; 2],
        a_color: [f32; 4],
        b_color: [f32; 4],
        a_text: String,
        b_text: String,
    },
    IfElse {
        data_type: WireSocketTypeV1,
        condition: bool,
        true_value: WireGroupPortValueV1,
        false_value: WireGroupPortValueV1,
    },
    Reroute,
    PromptV2 {
        text: String,
        attachments: Vec<WirePromptAttachmentV1>,
    },
    Text {
        value: String,
    },
    ToText {
        data_type: WireToTextDataTypeV1,
        number: f32,
        bool_val: bool,
        vec2: [f32; 2],
        color: [f32; 4],
        decimals: i32,
        pad_width: u8,
        color_format: WireToTextColorFormatV1,
    },
    ParseText {
        target: WireParseTextTargetV1,
        text: String,
        fallback_num: f32,
        fallback_bool: bool,
        fallback_color: [f32; 4],
    },
    JoinText {
        delimiter: String,
        skip_empty: bool,
    },
    TextTemplate {
        template: String,
        slot_count: usize,
        slot_defaults: Vec<String>,
    },
    ReplaceText {
        text: String,
        find: String,
        replace: String,
        use_regex: bool,
        case_sensitive: bool,
        replace_all: bool,
    },
    TextTransform {
        op: WireTextTransformOpV1,
        text: String,
        width: u32,
    },
    SliceSplitText {
        mode: WireSliceSplitModeV1,
        text: String,
        start: i32,
        length: i32,
        delimiter: String,
        index: i32,
        pattern: String,
    },
    TextInfo {
        text: String,
    },
    TextMatch {
        op: WireTextMatchOpV1,
        text: String,
        pattern: String,
        case_sensitive: bool,
    },
    TextToImage {
        text: String,
        font_family: String,
        font_size: f32,
        font_weight: u16,
        italic: bool,
        align: WireTextAlignV1,
        line_height: f32,
        color: [f32; 4],
        bg_color: [f32; 4],
        width: u32,
        height: u32,
        padding: u32,
        corner_radius: u32,
    },
    ImageToText {
        engine: WireOcrNodeEngineV1,
        output_mode: WireOcrNodeOutputModeV1,
        last_text: String,
    },
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum WireTextAlignV1 {
    Left,
    Center,
    Right,
    Justify,
}

impl From<crate::TextAlign> for WireTextAlignV1 {
    fn from(v: crate::TextAlign) -> Self {
        match v {
            crate::TextAlign::Left => Self::Left,
            crate::TextAlign::Center => Self::Center,
            crate::TextAlign::Right => Self::Right,
            crate::TextAlign::Justify => Self::Justify,
        }
    }
}

impl From<WireTextAlignV1> for crate::TextAlign {
    fn from(v: WireTextAlignV1) -> Self {
        match v {
            WireTextAlignV1::Left => Self::Left,
            WireTextAlignV1::Center => Self::Center,
            WireTextAlignV1::Right => Self::Right,
            WireTextAlignV1::Justify => Self::Justify,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum WireOcrNodeEngineV1 {
    Auto,
    OpenThaiV2,
    PpOcrV6,
    Ocrs,
    AiVision,
}

impl From<crate::OcrNodeEngine> for WireOcrNodeEngineV1 {
    fn from(v: crate::OcrNodeEngine) -> Self {
        match v {
            crate::OcrNodeEngine::Auto => Self::Auto,
            crate::OcrNodeEngine::OpenThaiV2 => Self::OpenThaiV2,
            crate::OcrNodeEngine::PpOcrV6 => Self::PpOcrV6,
            crate::OcrNodeEngine::Ocrs => Self::Ocrs,
            crate::OcrNodeEngine::AiVision => Self::AiVision,
        }
    }
}

impl From<WireOcrNodeEngineV1> for crate::OcrNodeEngine {
    fn from(v: WireOcrNodeEngineV1) -> Self {
        match v {
            WireOcrNodeEngineV1::Auto => Self::Auto,
            WireOcrNodeEngineV1::OpenThaiV2 => Self::OpenThaiV2,
            WireOcrNodeEngineV1::PpOcrV6 => Self::PpOcrV6,
            WireOcrNodeEngineV1::Ocrs => Self::Ocrs,
            WireOcrNodeEngineV1::AiVision => Self::AiVision,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum WireOcrNodeOutputModeV1 {
    Plain,
    Markdown,
}

impl From<crate::OcrNodeOutputMode> for WireOcrNodeOutputModeV1 {
    fn from(v: crate::OcrNodeOutputMode) -> Self {
        match v {
            crate::OcrNodeOutputMode::Plain => Self::Plain,
            crate::OcrNodeOutputMode::Markdown => Self::Markdown,
        }
    }
}

impl From<WireOcrNodeOutputModeV1> for crate::OcrNodeOutputMode {
    fn from(v: WireOcrNodeOutputModeV1) -> Self {
        match v {
            WireOcrNodeOutputModeV1::Plain => Self::Plain,
            WireOcrNodeOutputModeV1::Markdown => Self::Markdown,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum WireToTextDataTypeV1 {
    Number,
    Bool,
    Vec2,
    Color,
}

impl From<crate::ToTextDataType> for WireToTextDataTypeV1 {
    fn from(v: crate::ToTextDataType) -> Self {
        match v {
            crate::ToTextDataType::Number => Self::Number,
            crate::ToTextDataType::Bool => Self::Bool,
            crate::ToTextDataType::Vec2 => Self::Vec2,
            crate::ToTextDataType::Color => Self::Color,
        }
    }
}

impl From<WireToTextDataTypeV1> for crate::ToTextDataType {
    fn from(v: WireToTextDataTypeV1) -> Self {
        match v {
            WireToTextDataTypeV1::Number => Self::Number,
            WireToTextDataTypeV1::Bool => Self::Bool,
            WireToTextDataTypeV1::Vec2 => Self::Vec2,
            WireToTextDataTypeV1::Color => Self::Color,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum WireToTextColorFormatV1 {
    Hex,
    HexAlpha,
    Rgb,
    Rgba,
}

impl From<crate::ToTextColorFormat> for WireToTextColorFormatV1 {
    fn from(v: crate::ToTextColorFormat) -> Self {
        match v {
            crate::ToTextColorFormat::Hex => Self::Hex,
            crate::ToTextColorFormat::HexAlpha => Self::HexAlpha,
            crate::ToTextColorFormat::Rgb => Self::Rgb,
            crate::ToTextColorFormat::Rgba => Self::Rgba,
        }
    }
}

impl From<WireToTextColorFormatV1> for crate::ToTextColorFormat {
    fn from(v: WireToTextColorFormatV1) -> Self {
        match v {
            WireToTextColorFormatV1::Hex => Self::Hex,
            WireToTextColorFormatV1::HexAlpha => Self::HexAlpha,
            WireToTextColorFormatV1::Rgb => Self::Rgb,
            WireToTextColorFormatV1::Rgba => Self::Rgba,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum WireParseTextTargetV1 {
    Number,
    Bool,
    Color,
}

impl From<crate::ParseTextTarget> for WireParseTextTargetV1 {
    fn from(v: crate::ParseTextTarget) -> Self {
        match v {
            crate::ParseTextTarget::Number => Self::Number,
            crate::ParseTextTarget::Bool => Self::Bool,
            crate::ParseTextTarget::Color => Self::Color,
        }
    }
}

impl From<WireParseTextTargetV1> for crate::ParseTextTarget {
    fn from(v: WireParseTextTargetV1) -> Self {
        match v {
            WireParseTextTargetV1::Number => Self::Number,
            WireParseTextTargetV1::Bool => Self::Bool,
            WireParseTextTargetV1::Color => Self::Color,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum WireTextTransformOpV1 {
    Uppercase,
    Lowercase,
    TitleCase,
    SentenceCase,
    SwapCase,
    CamelCase,
    SnakeCase,
    KebabCase,
    Trim,
    TrimStart,
    TrimEnd,
    CollapseSpaces,
    SingleLine,
    RemoveBlankLines,
    Reverse,
    SortLines,
    UniqueLines,
    WrapLines,
    Slugify,
    StripMarkdown,
}

impl From<crate::TextTransformOp> for WireTextTransformOpV1 {
    fn from(v: crate::TextTransformOp) -> Self {
        match v {
            crate::TextTransformOp::Uppercase => Self::Uppercase,
            crate::TextTransformOp::Lowercase => Self::Lowercase,
            crate::TextTransformOp::TitleCase => Self::TitleCase,
            crate::TextTransformOp::SentenceCase => Self::SentenceCase,
            crate::TextTransformOp::SwapCase => Self::SwapCase,
            crate::TextTransformOp::CamelCase => Self::CamelCase,
            crate::TextTransformOp::SnakeCase => Self::SnakeCase,
            crate::TextTransformOp::KebabCase => Self::KebabCase,
            crate::TextTransformOp::Trim => Self::Trim,
            crate::TextTransformOp::TrimStart => Self::TrimStart,
            crate::TextTransformOp::TrimEnd => Self::TrimEnd,
            crate::TextTransformOp::CollapseSpaces => Self::CollapseSpaces,
            crate::TextTransformOp::SingleLine => Self::SingleLine,
            crate::TextTransformOp::RemoveBlankLines => Self::RemoveBlankLines,
            crate::TextTransformOp::Reverse => Self::Reverse,
            crate::TextTransformOp::SortLines => Self::SortLines,
            crate::TextTransformOp::UniqueLines => Self::UniqueLines,
            crate::TextTransformOp::WrapLines => Self::WrapLines,
            crate::TextTransformOp::Slugify => Self::Slugify,
            crate::TextTransformOp::StripMarkdown => Self::StripMarkdown,
        }
    }
}

impl From<WireTextTransformOpV1> for crate::TextTransformOp {
    fn from(v: WireTextTransformOpV1) -> Self {
        match v {
            WireTextTransformOpV1::Uppercase => Self::Uppercase,
            WireTextTransformOpV1::Lowercase => Self::Lowercase,
            WireTextTransformOpV1::TitleCase => Self::TitleCase,
            WireTextTransformOpV1::SentenceCase => Self::SentenceCase,
            WireTextTransformOpV1::SwapCase => Self::SwapCase,
            WireTextTransformOpV1::CamelCase => Self::CamelCase,
            WireTextTransformOpV1::SnakeCase => Self::SnakeCase,
            WireTextTransformOpV1::KebabCase => Self::KebabCase,
            WireTextTransformOpV1::Trim => Self::Trim,
            WireTextTransformOpV1::TrimStart => Self::TrimStart,
            WireTextTransformOpV1::TrimEnd => Self::TrimEnd,
            WireTextTransformOpV1::CollapseSpaces => Self::CollapseSpaces,
            WireTextTransformOpV1::SingleLine => Self::SingleLine,
            WireTextTransformOpV1::RemoveBlankLines => Self::RemoveBlankLines,
            WireTextTransformOpV1::Reverse => Self::Reverse,
            WireTextTransformOpV1::SortLines => Self::SortLines,
            WireTextTransformOpV1::UniqueLines => Self::UniqueLines,
            WireTextTransformOpV1::WrapLines => Self::WrapLines,
            WireTextTransformOpV1::Slugify => Self::Slugify,
            WireTextTransformOpV1::StripMarkdown => Self::StripMarkdown,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum WireSliceSplitModeV1 {
    Slice,
    SplitPick,
    Line,
    RegexExtract,
}

impl From<crate::SliceSplitMode> for WireSliceSplitModeV1 {
    fn from(v: crate::SliceSplitMode) -> Self {
        match v {
            crate::SliceSplitMode::Slice => Self::Slice,
            crate::SliceSplitMode::SplitPick => Self::SplitPick,
            crate::SliceSplitMode::Line => Self::Line,
            crate::SliceSplitMode::RegexExtract => Self::RegexExtract,
        }
    }
}

impl From<WireSliceSplitModeV1> for crate::SliceSplitMode {
    fn from(v: WireSliceSplitModeV1) -> Self {
        match v {
            WireSliceSplitModeV1::Slice => Self::Slice,
            WireSliceSplitModeV1::SplitPick => Self::SplitPick,
            WireSliceSplitModeV1::Line => Self::Line,
            WireSliceSplitModeV1::RegexExtract => Self::RegexExtract,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum WireTextMatchOpV1 {
    Contains,
    StartsWith,
    EndsWith,
    Equals,
    RegexMatch,
    IsEmpty,
}

impl From<crate::TextMatchOp> for WireTextMatchOpV1 {
    fn from(v: crate::TextMatchOp) -> Self {
        match v {
            crate::TextMatchOp::Contains => Self::Contains,
            crate::TextMatchOp::StartsWith => Self::StartsWith,
            crate::TextMatchOp::EndsWith => Self::EndsWith,
            crate::TextMatchOp::Equals => Self::Equals,
            crate::TextMatchOp::RegexMatch => Self::RegexMatch,
            crate::TextMatchOp::IsEmpty => Self::IsEmpty,
        }
    }
}

impl From<WireTextMatchOpV1> for crate::TextMatchOp {
    fn from(v: WireTextMatchOpV1) -> Self {
        match v {
            WireTextMatchOpV1::Contains => Self::Contains,
            WireTextMatchOpV1::StartsWith => Self::StartsWith,
            WireTextMatchOpV1::EndsWith => Self::EndsWith,
            WireTextMatchOpV1::Equals => Self::Equals,
            WireTextMatchOpV1::RegexMatch => Self::RegexMatch,
            WireTextMatchOpV1::IsEmpty => Self::IsEmpty,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum WirePromptAttachmentV1 {
    CanvasObject { key: String },
    File { path: String },
}

fn wire_params_from_node(
    params: &NodeParams,
    group_port_members: &[(usize, usize)],
) -> Result<WireNodeParamsV1, ShareError> {
    let default_gradient = BlankGradient::default();
    let default_num_cfg = GroupPortNumberConfig::default();

    let out = match params {
        NodeParams::Invert { amount } => WireNodeParamsV1::Invert { amount: *amount },
        NodeParams::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        } => WireNodeParamsV1::Levels {
            in_black: *in_black,
            in_white: *in_white,
            gamma: *gamma,
            out_black: *out_black,
            out_white: *out_white,
        },
        NodeParams::ImageOutput(s) => WireNodeParamsV1::ImageOutput {
            auto_enabled: s.auto_enabled,
            auto_delay_ms: s.auto_delay_ms,
            preview: match s.preview {
                PreviewResolution::Percent(p) => WirePreviewResolutionV1::Percent(p),
                PreviewResolution::LongEdge(px) => WirePreviewResolutionV1::LongEdge(px),
            },
            format: s.format.into(),
        },
        NodeParams::Value { value } => WireNodeParamsV1::Value { value: *value },
        NodeParams::Math { op, a, b, c, clamp } => {
            if !*clamp
                && c.abs() <= f32::EPSILON
                && let Ok(legacy_op) = WireMathOpV1::try_from(*op)
            {
                WireNodeParamsV1::Math {
                    op: legacy_op,
                    a: *a,
                    b: *b,
                }
            } else {
                WireNodeParamsV1::MathExt {
                    op: op.as_str().to_string(),
                    a: *a,
                    b: *b,
                    c: *c,
                    clamp: *clamp,
                }
            }
        }
        NodeParams::VectorMath {
            op,
            space,
            a,
            b,
            c,
            scale,
        } => WireNodeParamsV1::VectorMath {
            op: op.as_str().to_string(),
            space: space.as_str().to_string(),
            a: *a,
            b: *b,
            c: *c,
            scale: *scale,
        },
        NodeParams::MapRange {
            interpolation,
            clamp,
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
        } => WireNodeParamsV1::MapRange {
            interpolation: interpolation.as_str().to_string(),
            clamp: *clamp,
            value: *value,
            from_min: *from_min,
            from_max: *from_max,
            to_min: *to_min,
            to_max: *to_max,
            steps: *steps,
        },
        NodeParams::Clamp {
            mode,
            value,
            min,
            max,
        } => WireNodeParamsV1::Clamp {
            mode: mode.as_str().to_string(),
            value: *value,
            min: *min,
            max: *max,
        },
        NodeParams::Output => WireNodeParamsV1::Output,
        NodeParams::ImageInput { source } => WireNodeParamsV1::ImageInput {
            source: source.clone(),
        },
        NodeParams::Blank {
            width,
            height,
            unit,
            ppi,
            background,
            r,
            g,
            b,
            gradient,
        } => WireNodeParamsV1::Blank {
            width: *width,
            height: *height,
            unit: (*unit).into(),
            ppi: *ppi,
            background: (*background).into(),
            r: *r,
            g: *g,
            b: *b,
            gradient: if gradient.approx_eq(&default_gradient) {
                None
            } else {
                Some(WireBlankGradientV1 {
                    angle: gradient.angle,
                    stops: gradient
                        .stops
                        .iter()
                        .map(|stop| WireBlankGradientStopV1 {
                            position: stop.position,
                            r: stop.r,
                            g: stop.g,
                            b: stop.b,
                            a: stop.a,
                        })
                        .collect(),
                })
            },
        },
        NodeParams::Color {
            r,
            g,
            b,
            a,
            is_gradient,
            gradient,
        } => WireNodeParamsV1::Color {
            r: *r,
            g: *g,
            b: *b,
            a: *a,
            is_gradient: *is_gradient,
            gradient: Some(WireBlankGradientV1 {
                angle: gradient.angle,
                stops: gradient
                    .stops
                    .iter()
                    .map(|stop| WireBlankGradientStopV1 {
                        position: stop.position,
                        r: stop.r,
                        g: stop.g,
                        b: stop.b,
                        a: stop.a,
                    })
                    .collect(),
            }),
        },
        NodeParams::ColorRamp(ramp) => WireNodeParamsV1::ColorRamp {
            color_mode: ramp.color_mode.as_str().to_string(),
            interpolation: ramp.interpolation.as_str().to_string(),
            hue_interpolation: ramp.hue_interpolation.as_str().to_string(),
            factor: ramp.factor,
            stops: ramp
                .stops
                .iter()
                .map(|s| WireColorRampStopV1 {
                    position: s.position,
                    r: s.r,
                    g: s.g,
                    b: s.b,
                    a: s.a,
                })
                .collect(),
        },
        NodeParams::Channels {
            mode,
            custom_channels,
        } => WireNodeParamsV1::Channels {
            mode: match mode {
                ChannelMode::Separate => WireChannelModeV1::Separate,
                ChannelMode::Combine => WireChannelModeV1::Combine,
            },
            custom_channels: custom_channels.clone(),
        },
        NodeParams::Hsl {
            hue,
            saturation,
            lightness,
        } => WireNodeParamsV1::Hsl {
            hue: *hue,
            saturation: *saturation,
            lightness: *lightness,
        },
        NodeParams::Threshold { threshold } => WireNodeParamsV1::Threshold {
            threshold: *threshold,
        },
        NodeParams::ImageToAscii(opts) => WireNodeParamsV1::ImageToAscii {
            charset: opts.charset.as_str().to_string(),
            custom_chars: opts.custom_chars.clone(),
            dither: opts.dither.as_str().to_string(),
            width: opts.width,
            height: opts.height,
            brightness: opts.brightness,
            contrast: opts.contrast,
            invert: opts.invert,
            threshold: opts.threshold,
            cell_aspect: opts.cell_aspect,
            resize_board: opts.resize_board,
        },
        NodeParams::ChromaKey {
            key_r,
            key_g,
            key_b,
            similarity,
            smoothness,
            spill,
            clip_black,
            clip_white,
            choke,
            feather,
            invert_matte,
        } => WireNodeParamsV1::ChromaKey {
            key_r: *key_r,
            key_g: *key_g,
            key_b: *key_b,
            similarity: *similarity,
            smoothness: *smoothness,
            spill: *spill,
            clip_black: *clip_black,
            clip_white: *clip_white,
            choke: *choke,
            feather: *feather,
            invert_matte: *invert_matte,
        },
        NodeParams::Filters { filter, radius } => WireNodeParamsV1::Filters {
            filter: (*filter).into(),
            radius: *radius,
        },
        NodeParams::ResizeImage {
            filter,
            fit,
            width,
            height,
            scale,
            long_edge,
            lock_ratio,
        } => WireNodeParamsV1::ResizeImage {
            filter: (*filter).into(),
            fit: (*fit).into(),
            width: *width,
            height: *height,
            scale: *scale,
            long_edge: *long_edge,
            lock_ratio: *lock_ratio,
        },
        NodeParams::BlendingEffect { layers } => WireNodeParamsV1::BlendLayers {
            layers: layers
                .iter()
                .map(|layer| WireBlendLayerV1 {
                    name: layer.name.clone(),
                    mode: layer.mode.into(),
                    opacity: layer.opacity,
                    visible: layer.visible,
                    collapsed: layer.collapsed,
                })
                .collect(),
        },
        NodeParams::Mix { factor } => WireNodeParamsV1::Mix { factor: *factor },
        NodeParams::Transform {
            x,
            y,
            rotation,
            scale,
        } => WireNodeParamsV1::Transform {
            x: *x,
            y: *y,
            rotation: *rotation,
            scale: *scale,
        },
        NodeParams::DepthOfField {
            bokeh,
            blades,
            bokeh_rotation,
            bokeh_roundness,
            focus,
            range,
            size,
            max_size,
            lens,
        } => WireNodeParamsV1::DepthOfField {
            bokeh: (*bokeh).into(),
            blades: *blades,
            bokeh_rotation: *bokeh_rotation,
            bokeh_roundness: *bokeh_roundness,
            focus: *focus,
            range: *range,
            size: *size,
            max_size: *max_size,
            lens: if lens.is_off() {
                None
            } else {
                Some(WireLensEffectsV1 {
                    catseye: lens.catseye,
                    astigmatism: lens.astigmatism,
                    barndoors: lens.barndoors,
                    axial: lens.axial,
                    axial_colors: lens.axial_colors.into(),
                    eclipsed: lens.eclipsed,
                })
            },
        },
        NodeParams::VectorXy { mode, x, y } => WireNodeParamsV1::VectorXy {
            mode: match mode {
                VectorXyMode::Separate => WireVectorXyModeV1::Separate,
                VectorXyMode::Combine => WireVectorXyModeV1::Combine,
            },
            x: *x,
            y: *y,
        },
        NodeParams::Sum => WireNodeParamsV1::Sum,
        NodeParams::Reroute => WireNodeParamsV1::Reroute,
        NodeParams::Boolean { value } => WireNodeParamsV1::Boolean { value: *value },
        NodeParams::Prompt { text, attachments } => {
            if attachments.is_empty() {
                WireNodeParamsV1::Prompt { text: text.clone() }
            } else {
                WireNodeParamsV1::PromptV2 {
                    text: text.clone(),
                    attachments: attachments
                        .iter()
                        .map(|att| match att {
                            crate::data::PromptAttachment::CanvasObject { key } => {
                                WirePromptAttachmentV1::CanvasObject { key: key.clone() }
                            }
                            crate::data::PromptAttachment::File { path } => {
                                WirePromptAttachmentV1::File { path: path.clone() }
                            }
                        })
                        .collect(),
                }
            }
        }
        NodeParams::Ai(ai) => WireNodeParamsV1::Ai {
            prompt: String::new(),
            system_prompt: ai.system_prompt.clone(),
            provider_id: ai.provider_id.clone(),
            model: ai.model.clone(),
            output_mode: ai.output_mode.as_str().to_string(),
            file_path: String::new(),
        },
        NodeParams::Logic { op, a, b } => WireNodeParamsV1::Logic {
            op: (*op).into(),
            a: *a,
            b: *b,
        },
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
        } => WireNodeParamsV1::Compare {
            data_type: (*data_type).into(),
            op: (*op).into(),
            vec_mode: (*vec_mode).into(),
            epsilon: *epsilon,
            a_num: *a_num,
            b_num: *b_num,
            a_vec: *a_vec,
            b_vec: *b_vec,
            a_color: *a_color,
            b_color: *b_color,
            a_text: a_text.clone(),
            b_text: b_text.clone(),
        },
        NodeParams::IfElse {
            data_type,
            condition,
            true_value,
            false_value,
        } => WireNodeParamsV1::IfElse {
            data_type: (*data_type).into(),
            condition: *condition,
            true_value: true_value.into(),
            false_value: false_value.into(),
        },
        NodeParams::Text { value } => WireNodeParamsV1::Text {
            value: value.clone(),
        },
        NodeParams::ToText {
            data_type,
            number,
            bool_val,
            vec2,
            color,
            decimals,
            pad_width,
            color_format,
        } => WireNodeParamsV1::ToText {
            data_type: (*data_type).into(),
            number: *number,
            bool_val: *bool_val,
            vec2: *vec2,
            color: *color,
            decimals: *decimals,
            pad_width: *pad_width,
            color_format: (*color_format).into(),
        },
        NodeParams::ParseText {
            target,
            text,
            fallback_num,
            fallback_bool,
            fallback_color,
        } => WireNodeParamsV1::ParseText {
            target: (*target).into(),
            text: text.clone(),
            fallback_num: *fallback_num,
            fallback_bool: *fallback_bool,
            fallback_color: *fallback_color,
        },
        NodeParams::JoinText {
            delimiter,
            skip_empty,
        } => WireNodeParamsV1::JoinText {
            delimiter: delimiter.clone(),
            skip_empty: *skip_empty,
        },
        NodeParams::TextTemplate {
            template,
            slot_count,
            slot_defaults,
        } => WireNodeParamsV1::TextTemplate {
            template: template.clone(),
            slot_count: *slot_count,
            slot_defaults: slot_defaults.clone(),
        },
        NodeParams::ReplaceText {
            text,
            find,
            replace,
            use_regex,
            case_sensitive,
            replace_all,
        } => WireNodeParamsV1::ReplaceText {
            text: text.clone(),
            find: find.clone(),
            replace: replace.clone(),
            use_regex: *use_regex,
            case_sensitive: *case_sensitive,
            replace_all: *replace_all,
        },
        NodeParams::TextTransform { op, text, width } => WireNodeParamsV1::TextTransform {
            op: (*op).into(),
            text: text.clone(),
            width: *width,
        },
        NodeParams::SliceSplitText {
            mode,
            text,
            start,
            length,
            delimiter,
            index,
            pattern,
        } => WireNodeParamsV1::SliceSplitText {
            mode: (*mode).into(),
            text: text.clone(),
            start: *start,
            length: *length,
            delimiter: delimiter.clone(),
            index: *index,
            pattern: pattern.clone(),
        },
        NodeParams::TextInfo { text } => WireNodeParamsV1::TextInfo { text: text.clone() },
        NodeParams::TextMatch {
            op,
            text,
            pattern,
            case_sensitive,
        } => WireNodeParamsV1::TextMatch {
            op: (*op).into(),
            text: text.clone(),
            pattern: pattern.clone(),
            case_sensitive: *case_sensitive,
        },
        NodeParams::TextToImage(params) => WireNodeParamsV1::TextToImage {
            text: params.text.clone(),
            font_family: params.font_family.clone(),
            font_size: params.font_size,
            font_weight: params.font_weight,
            italic: params.italic,
            align: params.align.into(),
            line_height: params.line_height,
            color: params.color,
            bg_color: params.bg_color,
            width: params.width,
            height: params.height,
            padding: params.padding,
            corner_radius: params.corner_radius,
        },
        NodeParams::ImageToText(ocr) => WireNodeParamsV1::ImageToText {
            engine: ocr.engine.into(),
            output_mode: ocr.output_mode.into(),
            last_text: ocr.last_text.clone(),
        },
        NodeParams::NodeGroup(data) => {
            let mut ports = Vec::with_capacity(data.ports.len());
            for (port_idx, port) in data.ports.iter().enumerate() {
                let member_node = group_port_members
                    .iter()
                    .find_map(|&(pi, mi)| (pi == port_idx).then_some(mi))
                    .map(u32::try_from)
                    .transpose()
                    .map_err(|_| ShareError::TooManyNodes)?;
                let socket = if member_node.is_some() {
                    Some(WireSocketKeyV1::from_socket(port.socket))
                } else {
                    None
                };
                let number = if port.number == default_num_cfg {
                    None
                } else {
                    Some(WireGroupPortNumberConfigV1 {
                        min: port.number.min,
                        max: port.number.max,
                        step: port.number.step,
                        precision: port.number.precision,
                        unit: port.number.unit.clone(),
                        slider: port.number.slider,
                        integer: port.number.integer,
                        mask: port.number.mask,
                    })
                };
                ports.push(WireGroupPortV1 {
                    key: WireSocketKeyV1::from_socket(port.key),
                    label: port.label.clone(),
                    ty: port.ty.into(),
                    dir: port.dir.into(),
                    member_node,
                    socket,
                    description: port.description.clone(),
                    default_value: WireGroupPortValueV1::from(&port.default_value),
                    number,
                });
            }
            WireNodeParamsV1::NodeGroup(WireNodeGroupDataV1 {
                next_index: data.next_index,
                ports,
            })
        }
        NodeParams::GroupInput => WireNodeParamsV1::GroupInput,
        NodeParams::GroupOutput => WireNodeParamsV1::GroupOutput,
        NodeParams::CreateOutline { split_by_color } => WireNodeParamsV1::CreateOutline {
            split_by_color: *split_by_color,
        },
        NodeParams::FillStroke {
            fill_r,
            fill_g,
            fill_b,
            fill_a,
            fill_on,
            stroke_r,
            stroke_g,
            stroke_b,
            stroke_a,
            stroke_width,
        } => WireNodeParamsV1::FillStroke {
            fill_r: *fill_r,
            fill_g: *fill_g,
            fill_b: *fill_b,
            fill_a: *fill_a,
            fill_on: *fill_on,
            stroke_r: *stroke_r,
            stroke_g: *stroke_g,
            stroke_b: *stroke_b,
            stroke_a: *stroke_a,
            stroke_width: *stroke_width,
        },
        NodeParams::Rasterize { scale } => WireNodeParamsV1::Rasterize { scale: *scale },
        NodeParams::Light(_)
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
        | NodeParams::CropStraighten(_)
        | NodeParams::LensCorrection(_)
        | NodeParams::Offset(_)
        | NodeParams::PhotoMask(_)
        | NodeParams::BlackAndWhite(_)
        | NodeParams::ColorCalibration(_)
        | NodeParams::Scopes(_) => {
            let tmp = NodePayload::from_params(params.clone(), false);
            let (kind, _, val, _) = crate::io_v2::node_to_serde_parts(&tmp);
            WireNodeParamsV1::PhotoJson {
                kind,
                json: serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string()),
            }
        }
        NodeParams::Custom(custom) => {
            let json = serde_json::to_string(custom).map_err(|_| ShareError::DecodeFailed)?;
            if json.len() > MAX_CUSTOM_NODE_JSON_BYTES {
                return Err(ShareError::PayloadTooLarge);
            }
            WireNodeParamsV1::Custom { json }
        }
        NodeParams::Noise(noise) => WireNodeParamsV1::Noise {
            dimension: noise.dimension.as_str().to_string(),
            z: noise.z,
            kind: noise.kind.as_str().to_string(),
            fractal: noise.fractal.as_str().to_string(),
            seed: noise.seed,
            scale: noise.scale,
            offset_x: noise.offset_x,
            offset_y: noise.offset_y,
            tileable: noise.tileable,
            octaves: noise.octaves,
            lacunarity: noise.lacunarity,
            persistence: noise.persistence,
            metric: noise.metric.as_str().to_string(),
            worley_feature: noise.worley_feature.as_str().to_string(),
            jitter: noise.jitter,
            warp_strength: noise.warp_strength,
            warp_scale: noise.warp_scale,
            contrast: noise.contrast,
            brightness: noise.brightness,
            invert: noise.invert,
            color_mode: noise.color_mode.as_str().to_string(),
            color_a: noise.color_a,
            color_b: noise.color_b,
            width: noise.width,
            height: noise.height,
        },
        NodeParams::Tile {
            size_mode,
            columns,
            rows,
            mirror_x,
            mirror_y,
            offset_x,
            offset_y,
        } => WireNodeParamsV1::Tile {
            size_mode: size_mode.as_str().to_string(),
            columns: *columns,
            rows: *rows,
            mirror_x: *mirror_x,
            mirror_y: *mirror_y,
            offset_x: *offset_x,
            offset_y: *offset_y,
        },
    };
    Ok(out)
}

fn wire_params_into_node(
    wire: WireNodeParamsV1,
    node_count: usize,
) -> Result<(NodeParams, Vec<(usize, usize)>), ShareError> {
    let mut group_port_members = Vec::new();
    let params = match wire {
        WireNodeParamsV1::Invert { amount } => NodeParams::Invert { amount },
        WireNodeParamsV1::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        } => NodeParams::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        },
        WireNodeParamsV1::ImageOutput {
            auto_enabled,
            auto_delay_ms,
            preview,
            format,
        } => NodeParams::ImageOutput(OutputSettings {
            auto_enabled,
            auto_delay_ms,
            preview: match preview {
                WirePreviewResolutionV1::Percent(p) => PreviewResolution::Percent(p),
                WirePreviewResolutionV1::LongEdge(px) => PreviewResolution::LongEdge(px),
            },
            format: format.into(),
            auto_save_enabled: false,
            auto_save_path: None,
            file_name: String::new(),
        }),
        WireNodeParamsV1::Value { value } => NodeParams::Value { value },
        WireNodeParamsV1::Math { op, a, b } => NodeParams::Math {
            op: op.into(),
            a,
            b,
            c: 0.0,
            clamp: false,
        },
        WireNodeParamsV1::MathExt {
            op,
            a,
            b,
            c,
            clamp,
        } => NodeParams::Math {
            op: MathOp::parse(&op).ok_or(ShareError::DecodeFailed)?,
            a,
            b,
            c,
            clamp,
        },
        WireNodeParamsV1::VectorMath {
            op,
            space,
            a,
            b,
            c,
            scale,
        } => NodeParams::VectorMath {
            op: VectorMathOp::parse(&op).ok_or(ShareError::DecodeFailed)?,
            space: VectorSpace::parse(&space).ok_or(ShareError::DecodeFailed)?,
            a,
            b,
            c,
            scale,
        },
        WireNodeParamsV1::MapRange {
            interpolation,
            clamp,
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
        } => NodeParams::MapRange {
            interpolation: MapRangeInterpolation::parse(&interpolation)
                .ok_or(ShareError::DecodeFailed)?,
            clamp,
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
        },
        WireNodeParamsV1::Clamp {
            mode,
            value,
            min,
            max,
        } => NodeParams::Clamp {
            mode: ClampMode::parse(&mode).ok_or(ShareError::DecodeFailed)?,
            value,
            min,
            max,
        },
        WireNodeParamsV1::Output => NodeParams::Output,
        WireNodeParamsV1::ImageInput { source } => NodeParams::ImageInput { source },
        WireNodeParamsV1::Blank {
            width,
            height,
            unit,
            ppi,
            background,
            r,
            g,
            b,
            gradient,
        } => NodeParams::Blank {
            width,
            height,
            unit: unit.into(),
            ppi,
            background: background.into(),
            r,
            g,
            b,
            gradient: match gradient {
                Some(grad) => BlankGradient {
                    angle: grad.angle,
                    stops: grad
                        .stops
                        .into_iter()
                        .map(|s| BlankGradientStop::new(s.position, s.r, s.g, s.b, s.a))
                        .collect(),
                },
                None => BlankGradient::default(),
            },
        },
        WireNodeParamsV1::Color {
            r,
            g,
            b,
            a,
            is_gradient,
            gradient,
        } => NodeParams::Color {
            r,
            g,
            b,
            a,
            is_gradient,
            gradient: match gradient {
                Some(g) => BlankGradient {
                    angle: g.angle,
                    stops: g
                        .stops
                        .into_iter()
                        .map(|s| BlankGradientStop::new(s.position, s.r, s.g, s.b, s.a))
                        .collect(),
                },
                None => BlankGradient::default(),
            },
        },
        WireNodeParamsV1::ColorRamp {
            color_mode,
            interpolation,
            hue_interpolation,
            factor,
            stops,
        } => {
            let mut ramp = ColorRampParams {
                color_mode: ColorRampColorMode::parse(&color_mode).unwrap_or_default(),
                interpolation: ColorRampInterpolation::parse(&interpolation).unwrap_or_default(),
                hue_interpolation: ColorRampHueInterpolation::parse(&hue_interpolation)
                    .unwrap_or_default(),
                factor,
                stops: stops
                    .into_iter()
                    .map(|s| ColorRampStop::new(s.position, s.r, s.g, s.b, s.a))
                    .collect(),
            };
            ramp.sanitize();
            NodeParams::ColorRamp(ramp)
        }
        WireNodeParamsV1::Channels {
            mode,
            custom_channels,
        } => NodeParams::Channels {
            mode: match mode {
                WireChannelModeV1::Separate => ChannelMode::Separate,
                WireChannelModeV1::Combine => ChannelMode::Combine,
            },
            custom_channels,
        },
        WireNodeParamsV1::Hsl {
            hue,
            saturation,
            lightness,
        } => NodeParams::Hsl {
            hue,
            saturation,
            lightness,
        },
        WireNodeParamsV1::Threshold { threshold } => NodeParams::Threshold { threshold },
        WireNodeParamsV1::ImageToAscii {
            charset,
            custom_chars,
            dither,
            width,
            height,
            brightness,
            contrast,
            invert,
            threshold,
            cell_aspect,
            resize_board,
        } => NodeParams::ImageToAscii(crate::data::AsciiImageOptions {
            charset: crate::data::AsciiCharsetKind::parse(&charset),
            custom_chars,
            dither: crate::data::AsciiDither::parse(&dither),
            width,
            height,
            brightness,
            contrast,
            invert,
            threshold,
            cell_aspect,
            resize_board,
        }),
        WireNodeParamsV1::ChromaKey {
            key_r,
            key_g,
            key_b,
            similarity,
            smoothness,
            spill,
            clip_black,
            clip_white,
            choke,
            feather,
            invert_matte,
        } => NodeParams::ChromaKey {
            key_r,
            key_g,
            key_b,
            similarity,
            smoothness,
            spill,
            clip_black,
            clip_white,
            choke,
            feather,
            invert_matte,
        },
        WireNodeParamsV1::Filters { filter, radius } => NodeParams::Filters {
            filter: filter.into(),
            radius,
        },
        WireNodeParamsV1::ResizeImage {
            filter,
            fit,
            width,
            height,
            scale,
            long_edge,
            lock_ratio,
        } => NodeParams::ResizeImage {
            filter: filter.into(),
            fit: fit.into(),
            width,
            height,
            scale,
            long_edge,
            lock_ratio,
        },
        WireNodeParamsV1::BlendingEffect { mode, opacity } => NodeParams::BlendingEffect {
            layers: vec![
                BlendLayer::new(default_blend_layer_name(0)),
                BlendLayer {
                    name: default_blend_layer_name(1),
                    mode: mode.into(),
                    opacity,
                    visible: true,
                    collapsed: false,
                },
            ],
        },
        WireNodeParamsV1::Mix { factor } => NodeParams::Mix { factor },
        WireNodeParamsV1::Transform {
            x,
            y,
            rotation,
            scale,
        } => NodeParams::Transform {
            x,
            y,
            rotation,
            scale,
        },
        WireNodeParamsV1::DepthOfField {
            bokeh,
            blades,
            bokeh_rotation,
            bokeh_roundness,
            focus,
            range,
            size,
            max_size,
            lens,
        } => NodeParams::DepthOfField {
            bokeh: bokeh.into(),
            blades,
            bokeh_rotation,
            bokeh_roundness,
            focus,
            range,
            size,
            max_size,
            lens: match lens {
                Some(l) => LensEffects {
                    catseye: l.catseye,
                    astigmatism: l.astigmatism,
                    barndoors: l.barndoors,
                    axial: l.axial,
                    axial_colors: l.axial_colors.into(),
                    eclipsed: l.eclipsed,
                },
                None => LensEffects::default(),
            },
        },
        WireNodeParamsV1::VectorXy { mode, x, y } => NodeParams::VectorXy {
            mode: match mode {
                WireVectorXyModeV1::Separate => VectorXyMode::Separate,
                WireVectorXyModeV1::Combine => VectorXyMode::Combine,
            },
            x,
            y,
        },
        WireNodeParamsV1::Sum => NodeParams::Sum,
        WireNodeParamsV1::Reroute => NodeParams::Reroute,
        WireNodeParamsV1::Boolean { value } => NodeParams::Boolean { value },
        WireNodeParamsV1::Prompt { text } => NodeParams::Prompt {
            text,
            attachments: Vec::new(),
        },
        WireNodeParamsV1::PromptV2 { text, attachments } => {
            let mut params = NodeParams::Prompt {
                text,
                attachments: attachments
                    .into_iter()
                    .map(|att| match att {
                        WirePromptAttachmentV1::CanvasObject { key } => {
                            crate::data::PromptAttachment::CanvasObject { key }
                        }
                        WirePromptAttachmentV1::File { path } => {
                            crate::data::PromptAttachment::File { path }
                        }
                    })
                    .collect(),
            };
            params.sanitize();
            params
        }
        WireNodeParamsV1::Ai {
            prompt: _,
            system_prompt,
            provider_id,
            model,
            output_mode,
            file_path: _,
        } => NodeParams::Ai(crate::data::AiNodeParams {
            system_prompt,
            provider_id,
            model,
            output_mode: crate::data::AiOutputMode::parse(&output_mode).unwrap_or_default(),
            ..Default::default()
        }),
        WireNodeParamsV1::Logic { op, a, b } => NodeParams::Logic {
            op: op.into(),
            a,
            b,
        },
        WireNodeParamsV1::Compare {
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
        } => NodeParams::Compare {
            data_type: data_type.into(),
            op: op.into(),
            vec_mode: vec_mode.into(),
            epsilon: sanitize_compare_epsilon(epsilon),
            a_num,
            b_num,
            a_vec,
            b_vec,
            a_color,
            b_color,
            a_text,
            b_text,
        },
        WireNodeParamsV1::IfElse {
            data_type,
            condition,
            true_value,
            false_value,
        } => {
            let mut ty: SocketType = data_type.into();
            if !SocketType::ALL_USER_TYPES.contains(&ty) {
                ty = SocketType::Image;
            }
            let mut t_val: GroupPortValue = true_value.into();
            let mut f_val: GroupPortValue = false_value.into();
            crate::data::sanitize_group_port_value_for_type(ty, &mut t_val);
            crate::data::sanitize_group_port_value_for_type(ty, &mut f_val);
            NodeParams::IfElse {
                data_type: ty,
                condition,
                true_value: t_val,
                false_value: f_val,
            }
        }
        WireNodeParamsV1::Text { value } => NodeParams::Text { value },
        WireNodeParamsV1::ToText {
            data_type,
            number,
            bool_val,
            vec2,
            color,
            decimals,
            pad_width,
            color_format,
        } => {
            let mut params = NodeParams::ToText {
                data_type: data_type.into(),
                number,
                bool_val,
                vec2,
                color,
                decimals,
                pad_width,
                color_format: color_format.into(),
            };
            params.sanitize();
            params
        }
        WireNodeParamsV1::ParseText {
            target,
            text,
            fallback_num,
            fallback_bool,
            fallback_color,
        } => {
            let mut params = NodeParams::ParseText {
                target: target.into(),
                text,
                fallback_num,
                fallback_bool,
                fallback_color,
            };
            params.sanitize();
            params
        }
        WireNodeParamsV1::JoinText {
            delimiter,
            skip_empty,
        } => NodeParams::JoinText {
            delimiter,
            skip_empty,
        },
        WireNodeParamsV1::TextTemplate {
            template,
            slot_count,
            slot_defaults,
        } => {
            let mut params = NodeParams::TextTemplate {
                template,
                slot_count,
                slot_defaults,
            };
            params.sanitize();
            params
        }
        WireNodeParamsV1::ReplaceText {
            text,
            find,
            replace,
            use_regex,
            case_sensitive,
            replace_all,
        } => NodeParams::ReplaceText {
            text,
            find,
            replace,
            use_regex,
            case_sensitive,
            replace_all,
        },
        WireNodeParamsV1::TextTransform { op, text, width } => {
            let mut params = NodeParams::TextTransform {
                op: op.into(),
                text,
                width,
            };
            params.sanitize();
            params
        }
        WireNodeParamsV1::SliceSplitText {
            mode,
            text,
            start,
            length,
            delimiter,
            index,
            pattern,
        } => NodeParams::SliceSplitText {
            mode: mode.into(),
            text,
            start,
            length,
            delimiter,
            index,
            pattern,
        },
        WireNodeParamsV1::TextInfo { text } => NodeParams::TextInfo { text },
        WireNodeParamsV1::TextMatch {
            op,
            text,
            pattern,
            case_sensitive,
        } => NodeParams::TextMatch {
            op: op.into(),
            text,
            pattern,
            case_sensitive,
        },
        WireNodeParamsV1::TextToImage {
            text,
            font_family,
            font_size,
            font_weight,
            italic,
            align,
            line_height,
            color,
            bg_color,
            width,
            height,
            padding,
            corner_radius,
        } => {
            let mut params = crate::TextToImageParams {
                text,
                font_family,
                font_size,
                font_weight,
                italic,
                align: align.into(),
                line_height,
                color,
                bg_color,
                width,
                height,
                padding,
                corner_radius,
            };
            params.sanitize();
            NodeParams::TextToImage(params)
        }
        WireNodeParamsV1::ImageToText {
            engine,
            output_mode,
            last_text,
        } => NodeParams::ImageToText(crate::ImageToTextParams {
            engine: engine.into(),
            output_mode: output_mode.into(),
            last_text,
        }),
        WireNodeParamsV1::NodeGroup(group) => {
            let mut ports = Vec::with_capacity(group.ports.len());
            for (port_idx, wp) in group.ports.into_iter().enumerate() {
                if let Some(member) = wp.member_node {
                    let member_idx = member as usize;
                    if member_idx >= node_count {
                        return Err(ShareError::InvalidGraph("group port member out of range"));
                    }
                    group_port_members.push((port_idx, member_idx));
                }
                let key = wp.key.into_socket()?;
                let socket = match wp.socket {
                    Some(s) => s.into_socket()?,
                    None => SocketKey::VALUE,
                };
                let ty: SocketType = wp.ty.into();
                let dir: SocketDir = wp.dir.into();
                let number = match wp.number {
                    Some(n) => GroupPortNumberConfig {
                        min: n.min,
                        max: n.max,
                        step: n.step,
                        precision: n.precision,
                        unit: n.unit,
                        slider: n.slider,
                        integer: n.integer,
                        mask: n.mask,
                    },
                    None => GroupPortNumberConfig::default(),
                };
                let mut port = GroupPort {
                    key,
                    label: wp.label,
                    ty,
                    dir,
                    member_key: String::new(),
                    socket,
                    description: wp.description,
                    default_value: wp.default_value.into(),
                    number,
                };
                port.sanitize_default_value();
                ports.push(port);
            }
            NodeParams::NodeGroup(NodeGroupData {
                next_index: group.next_index,
                ports,
            })
        }
        WireNodeParamsV1::GroupInput => NodeParams::GroupInput,
        WireNodeParamsV1::GroupOutput => NodeParams::GroupOutput,
        WireNodeParamsV1::CreateOutline { split_by_color } => {
            NodeParams::CreateOutline { split_by_color }
        }
        WireNodeParamsV1::FillStroke {
            fill_r,
            fill_g,
            fill_b,
            fill_a,
            fill_on,
            stroke_r,
            stroke_g,
            stroke_b,
            stroke_a,
            stroke_width,
        } => NodeParams::FillStroke {
            fill_r,
            fill_g,
            fill_b,
            fill_a,
            fill_on,
            stroke_r,
            stroke_g,
            stroke_b,
            stroke_a,
            stroke_width,
        },
        WireNodeParamsV1::Rasterize { scale } => NodeParams::Rasterize { scale },
        WireNodeParamsV1::PhotoJson { kind, json } => {
            let val: serde_json::Value = serde_json::from_str(&json)
                .map_err(|_| ShareError::DecodeFailed)?;
            let node = crate::io_v2::node_from_serde_parts(&kind, false, val, None)
                .map_err(|_| ShareError::InvalidGraph("invalid photo node params"))?;
            node.params
        }
        WireNodeParamsV1::Custom { json } => {
            if json.len() > MAX_CUSTOM_NODE_JSON_BYTES {
                return Err(ShareError::PayloadTooLarge);
            }
            let mut custom: CustomNodeData =
                serde_json::from_str(&json).map_err(|_| ShareError::DecodeFailed)?;
            custom.sockets = custom
                .sockets
                .into_iter()
                .map(|s| SocketDef {
                    key: s.key,
                    ty: s.ty,
                    dir: s.dir,
                    multi: s.multi,
                    mask: s.mask,
                    handle_tag: s.handle_tag,
                })
                .collect();
            NodeParams::Custom(custom)
        }
        WireNodeParamsV1::BlendLayers { layers } => NodeParams::BlendingEffect {
            layers: layers
                .into_iter()
                .map(|layer| BlendLayer {
                    name: layer.name,
                    mode: layer.mode.into(),
                    opacity: layer.opacity,
                    visible: layer.visible,
                    collapsed: layer.collapsed,
                })
                .collect(),
        },
        WireNodeParamsV1::Noise {
            dimension,
            z,
            kind,
            fractal,
            seed,
            scale,
            offset_x,
            offset_y,
            tileable,
            octaves,
            lacunarity,
            persistence,
            metric,
            worley_feature,
            jitter,
            warp_strength,
            warp_scale,
            contrast,
            brightness,
            invert,
            color_mode,
            color_a,
            color_b,
            width,
            height,
        } => NodeParams::Noise(NoiseParams {
            dimension: NoiseDimension::parse(&dimension).ok_or(ShareError::DecodeFailed)?,
            z,
            kind: NoiseKind::parse(&kind).ok_or(ShareError::DecodeFailed)?,
            fractal: NoiseFractal::parse(&fractal).ok_or(ShareError::DecodeFailed)?,
            seed,
            scale,
            offset_x,
            offset_y,
            tileable,
            octaves,
            lacunarity,
            persistence,
            metric: NoiseMetric::parse(&metric).ok_or(ShareError::DecodeFailed)?,
            worley_feature: WorleyFeature::parse(&worley_feature).ok_or(ShareError::DecodeFailed)?,
            jitter,
            warp_strength,
            warp_scale,
            contrast,
            brightness,
            invert,
            color_mode: NoiseColorMode::parse(&color_mode).ok_or(ShareError::DecodeFailed)?,
            color_a,
            color_b,
            width,
            height,
        }),
        WireNodeParamsV1::Tile {
            size_mode,
            columns,
            rows,
            mirror_x,
            mirror_y,
            offset_x,
            offset_y,
        } => NodeParams::Tile {
            size_mode: TileSizeMode::parse(&size_mode).ok_or(ShareError::DecodeFailed)?,
            columns,
            rows,
            mirror_x,
            mirror_y,
            offset_x,
            offset_y,
        },
    };
    Ok((params, group_port_members))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{CustomNodeParamDef, CustomParamKind, GroupPortValue, Text};
    use crate::math::Transform2D;
    use crate::ops::{
        AddObject, ConnectSockets, GroupNodes, ImportSharedNodes, NewObject, OpResult,
    };
    use crate::session::Session;

    fn add_node_at(
        session: &mut Session,
        name: &str,
        payload: NodePayload,
        x: f32,
        y: f32,
    ) -> ObjectId {
        let OpResult::Done(id) = session.exec(AddObject {
            name: name.to_string(),
            object: NewObject::Node(payload),
            transform: Transform2D {
                translation: Vec2::new(x, y),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add node {name}");
        };
        id
    }

    #[test]
    fn round_trip_all_30_node_kinds_with_non_default_params_and_layout() {
        let mut session = Session::new(Vec2::new(1200.0, 900.0));
        let all_params: Vec<(&str, NodeParams)> = vec![
            ("Invert", NodeParams::Invert { amount: 42.5 }),
            (
                "Levels",
                NodeParams::Levels {
                    in_black: 12.0,
                    in_white: 240.0,
                    gamma: 1.45,
                    out_black: 4.0,
                    out_white: 250.0,
                },
            ),
            (
                "Output Image",
                NodeParams::ImageOutput(OutputSettings {
                    auto_enabled: false,
                    auto_delay_ms: 250,
                    preview: PreviewResolution::LongEdge(256),
                    format: OutputImageFormat::Tiff,
                    auto_save_enabled: true,
                    auto_save_path: Some("/tmp/secret/render.tif".into()),
                    file_name: String::new(),
                }),
            ),
            ("Value", NodeParams::Value { value: 3.25 }),
            (
                "Math",
                NodeParams::Math {
                    op: MathOp::Mul,
                    a: 2.5,
                    b: 4.0,
                    c: 0.0,
                    clamp: false,
                },
            ),
            ("Output", NodeParams::Output),
            (
                "Image Input",
                NodeParams::ImageInput {
                    source: "textures/photo.png".into(),
                },
            ),
            (
                "Blank",
                NodeParams::Blank {
                    width: 8.5,
                    height: 11.0,
                    unit: BlankUnit::Inches,
                    ppi: 150.0,
                    background: BlankBackground::Gradient,
                    r: 12.0,
                    g: 34.0,
                    b: 56.0,
                    gradient: BlankGradient {
                        angle: 45.0,
                        stops: vec![
                            BlankGradientStop::new(0.0, 255.0, 0.0, 0.0, 1.0),
                            BlankGradientStop::new(0.5, 0.0, 255.0, 0.0, 0.75),
                            BlankGradientStop::new(1.0, 0.0, 0.0, 255.0, 1.0),
                        ],
                    },
                },
            ),
            (
                "Color",
                NodeParams::Color {
                    r: 0.25,
                    g: 0.5,
                    b: 1.0,
                    a: 1.0,
                    is_gradient: false,
                    gradient: BlankGradient::default(),
                },
            ),
            (
                "Channels",
                NodeParams::Channels {
                    mode: ChannelMode::Combine,
                    custom_channels: vec!["Depth".into(), "Mask 1".into()],
                },
            ),
            (
                "HSL",
                NodeParams::Hsl {
                    hue: 25.0,
                    saturation: 120.0,
                    lightness: -10.0,
                },
            ),
            ("Threshold", NodeParams::Threshold { threshold: 135.0 }),
            (
                "Image to ASCII",
                NodeParams::ImageToAscii(crate::data::AsciiImageOptions {
                    charset: crate::data::AsciiCharsetKind::Braille,
                    custom_chars: String::new(),
                    dither: crate::data::AsciiDither::Bayer4x4,
                    width: 48,
                    height: None,
                    brightness: 0.1,
                    contrast: -0.2,
                    invert: true,
                    threshold: 0.45,
                    cell_aspect: 0.58,
                    resize_board: false,
                }),
            ),
            (
                "Chroma Key",
                NodeParams::ChromaKey {
                    key_r: 10.0,
                    key_g: 220.0,
                    key_b: 30.0,
                    similarity: 0.35,
                    smoothness: 0.12,
                    spill: 0.65,
                    clip_black: 0.05,
                    clip_white: 0.92,
                    choke: -1.5,
                    feather: 2.0,
                    invert_matte: true,
                },
            ),
            (
                "Filters",
                NodeParams::Filters {
                    filter: FilterMode::Sharpen,
                    radius: 4.5,
                },
            ),
            (
                "Resize Image",
                NodeParams::ResizeImage {
                    filter: ResizeFilter::CatmullRom,
                    fit: ResizeFit::LongEdge,
                    width: 1920,
                    height: 1080,
                    scale: 150.0,
                    long_edge: 1280,
                    lock_ratio: false,
                },
            ),
            (
                "Layers",
                NodeParams::BlendingEffect {
                    layers: vec![
                        BlendLayer {
                            name: "Multiply Pass".to_string(),
                            mode: BlendMode::Multiply,
                            opacity: 72.0,
                            visible: true,
                            collapsed: false,
                        },
                        BlendLayer {
                            name: "Glow".to_string(),
                            mode: BlendMode::Screen,
                            opacity: 45.0,
                            visible: false,
                            collapsed: true,
                        },
                    ],
                },
            ),
            ("Mix", NodeParams::Mix { factor: 0.38 }),
            (
                "Transform",
                NodeParams::Transform {
                    x: 15.0,
                    y: -25.0,
                    rotation: 33.5,
                    scale: 1.25,
                },
            ),
            (
                "Depth of Field",
                NodeParams::DepthOfField {
                    bokeh: BokehShape::Blades,
                    blades: 6,
                    bokeh_rotation: 15.0,
                    bokeh_roundness: 0.25,
                    focus: 0.4,
                    range: 0.15,
                    size: 18.0,
                    max_size: Some(24.0),
                    lens: LensEffects {
                        catseye: 0.3,
                        astigmatism: 0.2,
                        barndoors: 0.1,
                        axial: 0.4,
                        axial_colors: AxialFringe::GreenPurple,
                        eclipsed: true,
                    },
                },
            ),
            (
                "VectorXY",
                NodeParams::VectorXy {
                    mode: VectorXyMode::Combine,
                    x: 10.0,
                    y: -20.0,
                },
            ),
            ("Sum", NodeParams::Sum),
            ("Reroute", NodeParams::Reroute),
            (
                "Logic",
                NodeParams::Logic {
                    op: LogicOp::Xor,
                    a: true,
                    b: false,
                },
            ),
            (
                "Node Group",
                NodeParams::NodeGroup(NodeGroupData {
                    next_index: 1,
                    ports: vec![GroupPort {
                        key: SocketKey::intern("g0").unwrap(),
                        label: "Strength".into(),
                        ty: SocketType::Number,
                        dir: SocketDir::In,
                        member_key: String::new(),
                        socket: SocketKey::VALUE,
                        description: "Effect amount".into(),
                        default_value: GroupPortValue::Number(0.5),
                        number: GroupPortNumberConfig {
                            min: 0.0,
                            max: 1.0,
                            step: 0.05,
                            precision: 2,
                            unit: "%".into(),
                            slider: true,
                            integer: false,
                            mask: false,
                        },
                    }],
                }),
            ),
            ("Group Input", NodeParams::GroupInput),
            ("Group Output", NodeParams::GroupOutput),
            (
                "Create Outline",
                NodeParams::CreateOutline {
                    split_by_color: true,
                },
            ),
            (
                "Fill & Stroke",
                NodeParams::FillStroke {
                    fill_r: 0.2,
                    fill_g: 0.4,
                    fill_b: 0.8,
                    fill_a: 0.9,
                    fill_on: true,
                    stroke_r: 1.0,
                    stroke_g: 0.1,
                    stroke_b: 0.1,
                    stroke_a: 1.0,
                    stroke_width: 3.5,
                },
            ),
            ("Rasterize", NodeParams::Rasterize { scale: 3.0 }),
            (
                "Custom Node",
                NodeParams::Custom(CustomNodeData {
                    type_id: "acme.halftone".into(),
                    plugin_id: String::new(),
                    plugin_name: String::new(),
                    title: "Halftone".into(),
                    schema_version: 2,
                    sockets: vec![SocketDef {
                        key: SocketKey::IMAGE,
                        ty: SocketType::Image,
                        dir: SocketDir::In,
                        multi: false,
                        mask: false,
                        handle_tag: None,
                    }],
                    param_defs: vec![CustomNodeParamDef {
                        key: "dot_size".into(),
                        label: "Dot Size".into(),
                        kind: CustomParamKind::Float {
                            min: 1.0,
                            max: 32.0,
                            step: 1.0,
                        },
                        default: serde_json::json!(6.0),
                    }],
                    params: serde_json::json!({ "dot_size": 8.0, "monochrome": false }),
                }),
            ),
            (
                "Noise",
                NodeParams::Noise(NoiseParams {
                    dimension: NoiseDimension::D3,
                    z: 1.25,
                    kind: NoiseKind::Worley,
                    fractal: NoiseFractal::Ridged,
                    seed: 99,
                    scale: 6.5,
                    offset_x: -2.0,
                    offset_y: 3.5,
                    tileable: true,
                    octaves: 6,
                    lacunarity: 3.0,
                    persistence: 0.35,
                    metric: NoiseMetric::Chebyshev,
                    worley_feature: WorleyFeature::F2MinusF1,
                    jitter: 0.4,
                    warp_strength: 0.8,
                    warp_scale: 2.5,
                    contrast: 1.4,
                    brightness: -0.1,
                    invert: true,
                    color_mode: NoiseColorMode::ColorRamp,
                    color_a: [10, 20, 30, 255],
                    color_b: [240, 230, 220, 200],
                    width: 640,
                    height: 480,
                }),
            ),
        ];
        assert_eq!(all_params.len(), 32);

        let mut ids = Vec::new();
        for (i, (title, params)) in all_params.into_iter().enumerate() {
            let mut payload = NodePayload::from_params(params, i % 5 == 0);
            payload.width = payload.kind().default_width() + 40.0;
            payload.content_scale = 1.25;
            if payload.kind() == NodeKind::ImageOutput {
                payload.set_frame_size(340.0, 260.0);
            }
            let name = format!("{title} #{i}");
            let id = add_node_at(
                &mut session,
                &name,
                payload,
                100.0 + (i as f32) * 30.0,
                50.0 + (i as f32) * 15.0,
            );
            ids.push(id);
        }

        let encoded = encode_nodes_share_code(
            session.document(),
            &ids,
            ShareEncodeOptions {
                keep_local_paths: true,
            },
        )
        .unwrap();
        assert_eq!(encoded.node_count, 32);
        assert!(
            encoded.code.chars().all(|c| c.is_ascii_alphanumeric()),
            "Base58 output must be strictly alphanumeric"
        );

        let decoded = decode_node_share_code(&encoded.code).unwrap();
        assert_eq!(decoded.nodes.len(), 32);

        for (i, &orig_id) in ids.iter().enumerate() {
            let mut expected = match session.document().object_payload(orig_id).unwrap() {
                Payload::Node(n) => n,
                _ => unreachable!(),
            };
            if let NodeParams::ImageOutput(ref mut out) = expected.params {
                out.auto_save_enabled = false;
                out.auto_save_path = None;
            }
            expected.params.sanitize();
            let got = &decoded.nodes[i];
            assert_eq!(
                got.payload.params, expected.params,
                "params mismatch at {i}"
            );
            assert_eq!(got.payload.collapsed, expected.collapsed);
            assert!((got.payload.width - expected.width).abs() < 1e-3);
            assert!((got.payload.content_scale - expected.content_scale).abs() < 1e-3);
            if expected.kind() == NodeKind::ImageOutput {
                assert!(got.payload.height_locked);
                assert!((got.payload.height - expected.height).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn adaptive_compression_skips_deflate_when_tiny_and_compresses_larger_graphs() {
        let mut tiny = Session::new(Vec2::new(800.0, 600.0));
        let v = add_node_at(
            &mut tiny,
            "k7Qm2Xp9",
            NodePayload::from_params(NodeParams::Value { value: 12.345 }, false),
            10.0,
            20.0,
        );
        let tiny_out =
            encode_nodes_share_code(tiny.document(), &[v], ShareEncodeOptions::default()).unwrap();
        assert!(
            !tiny_out.compressed,
            "incompressible tiny node should skip deflate"
        );
        assert!(tiny_out.code.len() < 48, "got {}", tiny_out.code.len());

        let mut large = Session::new(Vec2::new(2000.0, 1200.0));
        let mut nodes = Vec::new();
        for i in 0..14 {
            let id = add_node_at(
                &mut large,
                &format!("Repeated Levels Node {i}"),
                NodePayload::new(NodeKind::Levels),
                (i as f32) * 280.0,
                40.0,
            );
            nodes.push(id);
        }
        for pair in nodes.windows(2) {
            assert!(
                large
                    .exec(ConnectSockets {
                        from_object: pair[0],
                        from_socket: SocketKey::IMAGE,
                        to_object: pair[1],
                        to_socket: SocketKey::IMAGE,
                    })
                    .is_done()
            );
        }
        let large_out =
            encode_nodes_share_code(large.document(), &nodes, ShareEncodeOptions::default())
                .unwrap();
        assert!(large_out.compressed);
        assert!(large_out.wire_bytes < large_out.raw_bytes);
        let decoded = decode_node_share_code(&large_out.code).unwrap();
        assert_eq!(decoded.nodes.len(), 14);
        assert_eq!(decoded.connections.len(), 13);
    }

    #[test]
    fn non_nodes_skipped_and_node_group_member_keys_remap_with_undo_redo() {
        let mut src = Session::new(Vec2::new(1000.0, 800.0));
        let val = add_node_at(
            &mut src,
            "Val",
            NodePayload::from_params(NodeParams::Value { value: 12.0 }, false),
            100.0,
            100.0,
        );
        let math = add_node_at(
            &mut src,
            "Math",
            NodePayload::from_params(
                NodeParams::Math {
                    op: MathOp::Add,
                    a: 1.0,
                    b: 2.0,
                    c: 0.0,
                    clamp: false,
                },
                false,
            ),
            400.0,
            100.0,
        );
        assert!(
            src.exec(ConnectSockets {
                from_object: val,
                from_socket: SocketKey::VALUE,
                to_object: math,
                to_socket: SocketKey::A,
            })
            .is_done()
        );

        let OpResult::Done(group_id) = src.exec(GroupNodes {
            ids: vec![val, math],
        }) else {
            panic!("group nodes");
        };
        let OpResult::Done(note_id) = src.exec(AddObject {
            name: "Sticky".into(),
            object: NewObject::Text(Text::new("ignore me")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text");
        };

        // Pin `math`'s socket `B` on the group so `member_key` is populated.
        let math_key = src.document().object(math).unwrap().key().to_string();
        if let Some(Payload::Node(mut np)) = src.document().object_payload(group_id)
            && let NodeParams::NodeGroup(ref mut data) = np.params
        {
            let key = data.alloc_key().unwrap();
            data.ports.push(GroupPort {
                key,
                label: "B Input".into(),
                ty: SocketType::Number,
                dir: SocketDir::In,
                member_key: math_key,
                socket: SocketKey::B,
                description: String::new(),
                default_value: GroupPortValue::Number(5.0),
                number: GroupPortNumberConfig::default(),
            });
            src.document_mut()
                .replace_payload(group_id, Payload::Node(np));
        }

        let out = encode_nodes_share_code(
            src.document(),
            &[group_id, note_id],
            ShareEncodeOptions::default(),
        )
        .unwrap();
        assert_eq!(out.skipped_non_nodes, 1);
        assert_eq!(out.node_count, 5);
        assert_eq!(out.connection_count, 1);

        let graph = decode_node_share_code(&out.code).unwrap();
        let mut dst = Session::new(Vec2::new(1000.0, 800.0));
        let OpResult::Done(imported) = dst.exec(ImportSharedNodes {
            graph,
            anchor_center: Vec2::new(500.0, 400.0),
        }) else {
            panic!("import shared nodes");
        };
        assert_eq!(imported.len(), 5);
        assert_eq!(dst.document().iter_connections().count(), 1);

        let dst_group = imported
            .iter()
            .copied()
            .find(|&id| is_node_group(dst.document(), id))
            .unwrap();
        let children = dst.document().children(dst_group);
        assert_eq!(children.len(), 4);

        let dst_math = children
            .iter()
            .copied()
            .find(|&id| {
                matches!(
                    dst.document().object_payload(id),
                    Some(Payload::Node(n)) if n.kind() == NodeKind::Math
                )
            })
            .unwrap();
        let dst_math_key = dst.document().object(dst_math).unwrap().key().to_string();
        let Payload::Node(dst_group_np) = dst.document().object_payload(dst_group).unwrap() else {
            unreachable!();
        };
        let NodeParams::NodeGroup(dst_group_data) = dst_group_np.params else {
            unreachable!();
        };
        assert_eq!(dst_group_data.ports.len(), 1);
        assert_eq!(dst_group_data.ports[0].member_key, dst_math_key);

        assert!(dst.undo());
        assert_eq!(dst.document().object_count(), 0);
        assert_eq!(dst.document().iter_connections().count(), 0);
        assert!(dst.redo());
        assert_eq!(dst.document().object_count(), 5);
        assert_eq!(dst.document().iter_connections().count(), 1);
        let Payload::Node(redone_group) = dst.document().object_payload(dst_group).unwrap() else {
            unreachable!();
        };
        let NodeParams::NodeGroup(redone_data) = redone_group.params else {
            unreachable!();
        };
        assert_eq!(redone_data.ports[0].member_key, dst_math_key);
    }

    #[test]
    fn url_hash_query_prefix_and_security_validation() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let n1 = add_node_at(
            &mut session,
            "Val",
            NodePayload::new(NodeKind::Value),
            0.0,
            0.0,
        );
        let code =
            encode_nodes_share_code(session.document(), &[n1], ShareEncodeOptions::default())
                .unwrap()
                .code;

        let url_variants = [
            format!("https://poe.ninja/poe2/passive-skill-tree/{code}"),
            format!("https://duckx.app/canvas#{code}"),
            format!("https://duckx.app/canvas#foo=1&share={code}"),
            format!("https://duckx.app/canvas?code={code}&v=1"),
            format!("https://duckx.app/canvas?n={code}#ignored"),
            format!("duckx:{code}"),
            format!("  duckx://share/{code}  "),
        ];
        for variant in url_variants {
            assert!(
                decode_node_share_code(&variant).is_ok(),
                "failed to decode {variant}"
            );
        }

        // Ordinary text & URLs should cleanly return None in try_decode.
        assert!(try_decode_node_share_code("hello world").is_none());
        assert!(try_decode_node_share_code("https://example.com/docs/intro").is_none());

        // Corruption -> ChecksumMismatch
        let mut chars: Vec<char> = code.chars().collect();
        let last = chars.len() - 1;
        chars[last] = if chars[last] == '2' { '3' } else { '2' };
        let corrupted: String = chars.into_iter().collect();
        assert_eq!(
            decode_node_share_code(&corrupted),
            Err(ShareError::ChecksumMismatch)
        );

        // Wrong magic -> InvalidFormat
        let bad_magic_frame = vec![0xAA, 0x01, 0, 0, 0, 0];
        let bad_magic = bs58::encode(bad_magic_frame).into_string();
        assert_eq!(
            decode_node_share_code(&bad_magic),
            Err(ShareError::InvalidFormat)
        );

        // Unsupported version & scope
        let bad_ver = bs58::encode([SHARE_MAGIC, 0x02, 0, 0, 0, 0]).into_string();
        assert_eq!(
            decode_node_share_code(&bad_ver),
            Err(ShareError::UnsupportedVersion(2))
        );
        let bad_scope = bs58::encode([SHARE_MAGIC, 0x21, 0, 0, 0, 0]).into_string();
        assert_eq!(
            decode_node_share_code(&bad_scope),
            Err(ShareError::UnsupportedScope(1))
        );

        // Crafted deflate zip-bomb -> PayloadTooLarge
        let big = vec![0u8; MAX_DECOMPRESSED_BYTES + 2048];
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&big).unwrap();
        let z = enc.finish().unwrap();
        let mut bomb = Vec::with_capacity(2 + z.len() + 4);
        bomb.push(SHARE_MAGIC);
        bomb.push(SHARE_VERSION_V1 | FLAG_COMPRESSED);
        bomb.extend_from_slice(&z);
        let crc = crc32fast::hash(&bomb);
        bomb.extend_from_slice(&crc.to_le_bytes());
        let bomb_code = bs58::encode(&bomb).into_string();
        assert_eq!(
            decode_node_share_code(&bomb_code),
            Err(ShareError::PayloadTooLarge)
        );
    }

    #[test]
    fn privacy_sanitization_strips_canvas_and_local_paths() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let canvas_in = add_node_at(
            &mut session,
            "InCanvas",
            NodePayload::from_params(
                NodeParams::ImageInput {
                    source: "canvas:2:1".into(),
                },
                false,
            ),
            0.0,
            0.0,
        );
        let local_in = add_node_at(
            &mut session,
            "InLocal",
            NodePayload::from_params(
                NodeParams::ImageInput {
                    source: "C:\\Users\\Alice\\secret.png".into(),
                },
                false,
            ),
            300.0,
            0.0,
        );
        let out_node = add_node_at(
            &mut session,
            "Out",
            NodePayload::from_params(
                NodeParams::ImageOutput(OutputSettings {
                    auto_save_enabled: true,
                    auto_save_path: Some("C:\\Users\\Alice\\out.png".into()),
                    file_name: String::new(),
                    ..OutputSettings::default()
                }),
                false,
            ),
            600.0,
            0.0,
        );

        let out = encode_nodes_share_code(
            session.document(),
            &[canvas_in, local_in, out_node],
            ShareEncodeOptions::default(),
        )
        .unwrap();
        assert_eq!(out.stripped_local_paths, 1);

        let decoded = decode_node_share_code(&out.code).unwrap();
        assert_eq!(
            decoded.nodes[0].payload.params,
            NodeParams::ImageInput {
                source: String::new()
            }
        );
        assert_eq!(
            decoded.nodes[1].payload.params,
            NodeParams::ImageInput {
                source: String::new()
            }
        );
        match &decoded.nodes[2].payload.params {
            NodeParams::ImageOutput(s) => {
                assert!(!s.auto_save_enabled);
                assert_eq!(s.auto_save_path, None);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn wire_blend_mode_v1_preserves_legacy_discriminants_and_round_trips_all() {
        let legacy = [
            BlendMode::Normal,
            BlendMode::Multiply,
            BlendMode::Screen,
            BlendMode::Overlay,
            BlendMode::Darken,
            BlendMode::Lighten,
        ];
        for (idx, mode) in legacy.into_iter().enumerate() {
            let wire = WireBlendModeV1::from(mode);
            let encoded = postcard::to_stdvec(&wire).expect("postcard encode");
            assert_eq!(
                encoded,
                vec![idx as u8],
                "discriminant changed for {mode:?}"
            );
        }

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut node_ids = Vec::new();
        for (chunk_idx, chunk) in BlendMode::ALL
            .chunks(crate::data::MAX_BLEND_LAYERS)
            .enumerate()
        {
            let layers = chunk
                .iter()
                .enumerate()
                .map(|(i, &mode)| BlendLayer {
                    name: format!("L{i}"),
                    mode,
                    opacity: 100.0,
                    visible: true,
                    collapsed: false,
                })
                .collect();
            let id = add_node_at(
                &mut session,
                &format!("Layers{chunk_idx}"),
                NodePayload::from_params(NodeParams::BlendingEffect { layers }, false),
                chunk_idx as f32 * 250.0,
                0.0,
            );
            node_ids.push(id);
        }

        let out =
            encode_nodes_share_code(session.document(), &node_ids, ShareEncodeOptions::default())
                .expect("encode share code");
        let decoded = decode_node_share_code(&out.code).expect("decode share code");
        let decoded_modes: Vec<BlendMode> = decoded
            .nodes
            .iter()
            .flat_map(|n| match &n.payload.params {
                NodeParams::BlendingEffect { layers } => layers.iter().map(|l| l.mode).collect(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(decoded_modes.as_slice(), &BlendMode::ALL);
    }

    #[test]
    fn share_code_round_trips_tile_node() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let tile = add_node_at(
            &mut session,
            "Tile",
            NodePayload::from_params(
                NodeParams::Tile {
                    size_mode: TileSizeMode::Expand,
                    columns: 5,
                    rows: 5,
                    mirror_x: true,
                    mirror_y: false,
                    offset_x: 0.5,
                    offset_y: -0.25,
                },
                false,
            ),
            0.0,
            0.0,
        );
        let out =
            encode_nodes_share_code(session.document(), &[tile], ShareEncodeOptions::default())
                .expect("encode tile");
        let decoded = decode_node_share_code(&out.code).expect("decode tile");
        assert_eq!(decoded.nodes.len(), 1);
        assert_eq!(
            decoded.nodes[0].payload.params,
            NodeParams::Tile {
                size_mode: TileSizeMode::Expand,
                columns: 5,
                rows: 5,
                mirror_x: true,
                mirror_y: false,
                offset_x: 0.5,
                offset_y: -0.25,
            }
        );
    }

    #[test]
    fn color_and_color_ramp_share_round_trip() {
        let mut doc = Document::new();
        let color = doc
            .add_node(
                "C",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 0.2,
                        g: 0.6,
                        b: 0.8,
                        a: 0.7,
                        is_gradient: true,
                        gradient: BlankGradient {
                            angle: 45.0,
                            stops: vec![
                                BlankGradientStop::new(0.0, 10.0, 20.0, 30.0, 1.0),
                                BlankGradientStop::new(1.0, 200.0, 210.0, 220.0, 0.8),
                            ],
                        },
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let ramp_params = ColorRampParams {
            color_mode: ColorRampColorMode::Hsl,
            interpolation: ColorRampInterpolation::Cardinal,
            hue_interpolation: ColorRampHueInterpolation::Clockwise,
            factor: 0.42,
            stops: vec![
                ColorRampStop::new(0.1, 0.9, 0.2, 0.1, 1.0),
                ColorRampStop::new(0.9, 0.1, 0.3, 0.95, 0.4),
            ],
        };
        let ramp = doc
            .add_node(
                "R",
                NodePayload::from_params(NodeParams::ColorRamp(ramp_params.clone()), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = encode_nodes_share_code(&doc, &[color, ramp], ShareEncodeOptions::default())
            .expect("encode color and color_ramp");
        let decoded = decode_node_share_code(&out.code).expect("decode color and color_ramp");
        assert_eq!(decoded.nodes.len(), 2);
        assert_eq!(
            decoded.nodes[0].payload.params,
            NodeParams::Color {
                r: 0.2,
                g: 0.6,
                b: 0.8,
                a: 0.7,
                is_gradient: true,
                gradient: BlankGradient {
                    angle: 45.0,
                    stops: vec![
                        BlankGradientStop::new(0.0, 10.0, 20.0, 30.0, 1.0),
                        BlankGradientStop::new(1.0, 200.0, 210.0, 220.0, 0.8),
                    ],
                },
            }
        );
        assert_eq!(
            decoded.nodes[1].payload.params,
            NodeParams::ColorRamp(ramp_params)
        );
    }

    #[test]
    fn round_trip_boolean_logic_compare_and_if_else_share_code() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let b_id = add_node_at(
            &mut session,
            "Flag",
            NodePayload::from_params(NodeParams::Boolean { value: true }, false),
            0.0,
            0.0,
        );
        let logic_id = add_node_at(
            &mut session,
            "Gate",
            NodePayload::from_params(
                NodeParams::Logic {
                    op: LogicOp::Nimply,
                    a: true,
                    b: false,
                },
                false,
            ),
            100.0,
            0.0,
        );
        let cmp_id = add_node_at(
            &mut session,
            "Cmp",
            NodePayload::from_params(
                NodeParams::Compare {
                    data_type: CompareDataType::Vec2,
                    op: CompareOp::Equal,
                    vec_mode: CompareVecMode::Length,
                    epsilon: 0.002,
                    a_num: 1.0,
                    b_num: 2.0,
                    a_vec: [3.0, 4.0],
                    b_vec: [5.0, 0.0],
                    a_color: [0.2, 0.4, 0.6, 1.0],
                    b_color: [0.8, 0.6, 0.4, 1.0],
                    a_text: "a".into(),
                    b_text: "b".into(),
                },
                false,
            ),
            200.0,
            0.0,
        );
        let if_id = add_node_at(
            &mut session,
            "Branch",
            NodePayload::from_params(
                NodeParams::IfElse {
                    data_type: SocketType::Text,
                    condition: true,
                    true_value: GroupPortValue::Text("yes".into()),
                    false_value: GroupPortValue::Text("no".into()),
                },
                false,
            ),
            300.0,
            0.0,
        );
        let out = encode_nodes_share_code(
            session.document(),
            &[b_id, logic_id, cmp_id, if_id],
            ShareEncodeOptions::default(),
        )
        .expect("encode bool nodes");
        let decoded = decode_node_share_code(&out.code).expect("decode bool nodes");
        assert_eq!(decoded.nodes.len(), 4);
        assert_eq!(
            decoded.nodes[0].payload.params,
            NodeParams::Boolean { value: true }
        );
        assert_eq!(
            decoded.nodes[1].payload.params,
            NodeParams::Logic {
                op: LogicOp::Nimply,
                a: true,
                b: false,
            }
        );
        assert_eq!(
            decoded.nodes[2].payload.params,
            session
                .document()
                .object_payload(cmp_id)
                .and_then(|p| match p {
                    Payload::Node(n) => Some(n.params),
                    _ => None,
                })
                .unwrap()
        );
        assert_eq!(
            decoded.nodes[3].payload.params,
            NodeParams::IfElse {
                data_type: SocketType::Text,
                condition: true,
                true_value: GroupPortValue::Text("yes".into()),
                false_value: GroupPortValue::Text("no".into()),
            }
        );
    }

    #[test]
    fn noise_v1_share_round_trips_white_gaussian_film_grain_and_rgb() {
        let mut doc = Document::new();
        let mut ids = Vec::new();
        for (name, kind, color_mode) in [
            ("White Noise (RGB)", NoiseKind::White, NoiseColorMode::Rgb),
            ("Monochrome Noise", NoiseKind::Gaussian, NoiseColorMode::Grayscale),
            ("Film Grain", NoiseKind::FilmGrain, NoiseColorMode::Grayscale),
        ] {
            let id = doc
                .add_node(
                    name,
                    NodePayload::from_params(
                        NodeParams::Noise(NoiseParams {
                            kind,
                            color_mode,
                            scale: 256.0,
                            ..NoiseParams::default()
                        }),
                        false,
                    ),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            ids.push(id);
        }
        let encoded = encode_nodes_share_code(&doc, &ids, ShareEncodeOptions::default()).unwrap();
        let decoded = decode_node_share_code(&encoded.code).unwrap();
        assert_eq!(decoded.nodes.len(), 3);
        let got: Vec<_> = decoded
            .nodes
            .iter()
            .map(|n| match &n.payload.params {
                NodeParams::Noise(p) => (n.name.as_str(), p.kind, p.color_mode),
                other => panic!("expected noise, got {other:?}"),
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("White Noise (RGB)", NoiseKind::White, NoiseColorMode::Rgb),
                ("Monochrome Noise", NoiseKind::Gaussian, NoiseColorMode::Grayscale),
                ("Film Grain", NoiseKind::FilmGrain, NoiseColorMode::Grayscale),
            ]
        );
    }

    #[test]
    fn prompt_attachments_share_code_roundtrip_and_stripping() {
        let mut doc = Document::new();
        let prompt_id = doc
            .add_node(
                "MyPrompt",
                NodePayload::from_params(
                    NodeParams::Prompt {
                        text: "Describe these".to_string(),
                        attachments: vec![
                            crate::data::PromptAttachment::CanvasObject {
                                key: "obj_123".to_string(),
                            },
                            crate::data::PromptAttachment::File {
                                path: "C:\\tmp\\ref.png".to_string(),
                            },
                        ],
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        // Default: keep_local_paths = false strips File and CanvasObject.
        let encoded_stripped =
            encode_nodes_share_code(&doc, &[prompt_id], ShareEncodeOptions::default()).unwrap();
        assert_eq!(encoded_stripped.stripped_local_paths, 1);
        let decoded_stripped = decode_node_share_code(&encoded_stripped.code).unwrap();
        assert_eq!(decoded_stripped.nodes.len(), 1);
        match &decoded_stripped.nodes[0].payload.params {
            NodeParams::Prompt { text, attachments } => {
                assert_eq!(text, "Describe these");
                assert!(attachments.is_empty());
            }
            other => panic!("expected prompt, got {other:?}"),
        }

        // keep_local_paths = true keeps File, still drops CanvasObject.
        let encoded_keep = encode_nodes_share_code(
            &doc,
            &[prompt_id],
            ShareEncodeOptions {
                keep_local_paths: true,
            },
        )
        .unwrap();
        assert_eq!(encoded_keep.stripped_local_paths, 0);
        let decoded_keep = decode_node_share_code(&encoded_keep.code).unwrap();
        match &decoded_keep.nodes[0].payload.params {
            NodeParams::Prompt { text, attachments } => {
                assert_eq!(text, "Describe these");
                assert_eq!(
                    attachments,
                    &vec![crate::data::PromptAttachment::File {
                        path: "C:\\tmp\\ref.png".to_string()
                    }]
                );
            }
            other => panic!("expected prompt, got {other:?}"),
        }
    }

    #[test]
    fn text_nodes_share_round_trip() {
        let mut doc = Document::new();
        let mut ids = Vec::new();
        for (name, params) in [
            (
                "Txt",
                NodeParams::Text {
                    value: "hello".into(),
                },
            ),
            (
                "ToTxt",
                NodeParams::ToText {
                    data_type: crate::ToTextDataType::Number,
                    number: 7.0,
                    bool_val: true,
                    vec2: [1.0, 2.0],
                    color: [1.0, 0.5, 0.0, 1.0],
                    decimals: 2,
                    pad_width: 4,
                    color_format: crate::ToTextColorFormat::HexAlpha,
                },
            ),
            (
                "ParseTxt",
                NodeParams::ParseText {
                    target: crate::ParseTextTarget::Color,
                    text: "#FF8000".into(),
                    fallback_num: 1.0,
                    fallback_bool: false,
                    fallback_color: [0.0, 0.0, 0.0, 1.0],
                },
            ),
            (
                "JoinTxt",
                NodeParams::JoinText {
                    delimiter: ",".into(),
                    skip_empty: false,
                },
            ),
            (
                "Tpl",
                NodeParams::TextTemplate {
                    template: "{a}-{b}".into(),
                    slot_count: 3,
                    slot_defaults: vec!["x".into(), "y".into(), "z".into()],
                },
            ),
            (
                "Rep",
                NodeParams::ReplaceText {
                    text: "abc".into(),
                    find: "a".into(),
                    replace: "b".into(),
                    use_regex: true,
                    case_sensitive: false,
                    replace_all: false,
                },
            ),
            (
                "Xf",
                NodeParams::TextTransform {
                    op: crate::TextTransformOp::WrapLines,
                    text: "hi".into(),
                    width: 20,
                },
            ),
            (
                "Slice",
                NodeParams::SliceSplitText {
                    mode: crate::SliceSplitMode::RegexExtract,
                    text: "v1".into(),
                    start: 1,
                    length: 2,
                    delimiter: ";".into(),
                    index: 1,
                    pattern: r"(\d+)".into(),
                },
            ),
            (
                "Info",
                NodeParams::TextInfo {
                    text: "a b".into(),
                },
            ),
            (
                "Match",
                NodeParams::TextMatch {
                    op: crate::TextMatchOp::StartsWith,
                    text: "Duckx".into(),
                    pattern: "Du".into(),
                    case_sensitive: true,
                },
            ),
            (
                "TTI",
                NodeParams::TextToImage(crate::TextToImageParams {
                    text: "Badge".into(),
                    font_family: "Google Sans".into(),
                    font_size: 32.0,
                    font_weight: 700,
                    italic: true,
                    align: crate::TextAlign::Justify,
                    line_height: 1.4,
                    color: [1.0, 1.0, 1.0, 1.0],
                    bg_color: [0.1, 0.2, 0.8, 1.0],
                    width: 400,
                    height: 120,
                    padding: 20,
                    corner_radius: 12,
                }),
            ),
            (
                "OCR",
                NodeParams::ImageToText(crate::ImageToTextParams {
                    engine: crate::OcrNodeEngine::PpOcrV6,
                    output_mode: crate::OcrNodeOutputMode::Markdown,
                    last_text: "Extracted".into(),
                }),
            ),
        ] {
            ids.push(
                doc.add_node(
                    name,
                    NodePayload::from_params(params, false),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap(),
            );
        }

        let encoded = encode_nodes_share_code(&doc, &ids, ShareEncodeOptions::default()).unwrap();
        let decoded = decode_node_share_code(&encoded.code).unwrap();
        assert_eq!(decoded.nodes.len(), ids.len());
        assert!(matches!(
            &decoded.nodes[0].payload.params,
            NodeParams::Text { value } if value == "hello"
        ));
        assert!(matches!(
            &decoded.nodes[4].payload.params,
            NodeParams::TextTemplate { slot_count: 3, .. }
        ));
        assert!(matches!(
            &decoded.nodes[6].payload.params,
            NodeParams::TextTransform {
                op: crate::TextTransformOp::WrapLines,
                width: 20,
                ..
            }
        ));
        assert!(matches!(
            &decoded.nodes[9].payload.params,
            NodeParams::TextMatch {
                op: crate::TextMatchOp::StartsWith,
                case_sensitive: true,
                ..
            }
        ));
        assert!(matches!(
            &decoded.nodes[10].payload.params,
            NodeParams::TextToImage(p)
                if p.text == "Badge"
                    && p.font_weight == 700
                    && p.align == crate::TextAlign::Justify
                    && p.width == 400
                    && p.height == 120
        ));
        assert!(matches!(
            &decoded.nodes[11].payload.params,
            NodeParams::ImageToText(o)
                if o.engine == crate::OcrNodeEngine::PpOcrV6
                    && o.output_mode == crate::OcrNodeOutputMode::Markdown
                    && o.last_text == "Extracted"
        ));
    }

}
