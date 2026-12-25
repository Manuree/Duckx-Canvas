//! Public JSON payload codec, merge-patching, and document introspection for CLI and AI agents.
//!
//! Reuses the `.duckx` JSON codecs in [`crate::io`] and [`crate::io_v2`] as the
//! single source of truth so scripts, CLI commands, and saved `.duckx` packages
//! share identical field names and validation rules.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::data::{
    AsciiArtboard, Bookmark, CodeBlock, ComicGrid, CopyFiles, Document, Draw, DrawStroke, Flow,
    FlowEnd, Frame, Group, Line, Markdown, NodeKind, NodePayload, Payload, Rgba, ScheduledTasks,
    SocketDir, SocketType, Text, TodoList, VectorPath,
};
use crate::io::{non_node_parts_to_payload, non_node_payload_to_parts};
use crate::io_v2::{
    V2OutputSettings, apply_saved_node_frame, node_from_serde_parts, node_to_serde_parts,
};
use crate::math::Vec2;
use crate::{ObjectId, PayloadId};

const SUPPORTED_PAYLOAD_KINDS: [&str; 20] = [
    "path",
    "image",
    "animated_image",
    "svg",
    "text",
    "code_block",
    "markdown",
    "bookmark",
    "todo_list",
    "scheduled_tasks",
    "copy_files",
    "ascii_artboard",
    "comic_grid",
    "frame",
    "group",
    "draw",
    "line",
    "node",
    "flow",
    "placeholder",
];

/// Returns all canonical `Payload` kind names accepted by [`payload_from_kind_and_json`].
pub fn supported_payload_kinds() -> &'static [&'static str] {
    &SUPPORTED_PAYLOAD_KINDS
}

/// Returns the canonical snake_case payload kind name for `payload`.
pub fn payload_kind(payload: &Payload) -> &'static str {
    match payload {
        Payload::Path(_) => "path",
        Payload::Image(_) => "image",
        Payload::AnimatedImage(_) => "animated_image",
        Payload::Svg(_) => "svg",
        Payload::Text(_) => "text",
        Payload::CodeBlock(_) => "code_block",
        Payload::Markdown(_) => "markdown",
        Payload::Bookmark(_) => "bookmark",
        Payload::TodoList(_) => "todo_list",
        Payload::ScheduledTasks(_) => "scheduled_tasks",
        Payload::CopyFiles(_) => "copy_files",
        Payload::AsciiArtboard(_) => "ascii_artboard",
        Payload::ComicGrid(_) => "comic_grid",
        Payload::Frame(_) => "frame",
        Payload::Group(_) => "group",
        Payload::Draw(_) => "draw",
        Payload::Line(_) => "line",
        Payload::Node(_) => "node",
        Payload::Flow(_) => "flow",
        Payload::Placeholder(_) => "placeholder",
    }
}

/// Normalizes common aliases (e.g. `"code"` -> `"code_block"`, `"todo"` -> `"todo_list"`).
pub fn canonical_kind_name(kind: &str) -> &str {
    match kind.trim() {
        "code" => "code_block",
        "todo" => "todo_list",
        "rect" | "rectangle" => "path",
        other => other,
    }
}

/// Recursively merges `patch` into `base` (RFC 7396-like for objects, preserving `null`
/// on keys so optional serde fields clear to `None`).
pub fn json_merge_patch(base: &mut serde_json::Value, patch: serde_json::Value) {
    match (base, patch) {
        (serde_json::Value::Object(base_map), serde_json::Value::Object(patch_map)) => {
            for (k, v) in patch_map {
                match base_map.get_mut(&k) {
                    Some(existing) => json_merge_patch(existing, v),
                    None => {
                        base_map.insert(k, v);
                    }
                }
            }
        }
        (base_slot, patch_val) => {
            *base_slot = patch_val;
        }
    }
}

/// Serializes any [`Payload`] into `(canonical_kind, data_json)`.
///
/// For `Payload::Node`, `kind` is `"node"` and `data_json` includes `"kind"` (the node kind),
/// `"collapsed"`, layout sizing fields, `"params"`, and (for `image_output`) `"output"`.
pub fn payload_to_json(payload: &Payload) -> (String, serde_json::Value) {
    if let Some(parts) = non_node_payload_to_parts(payload) {
        return parts;
    }
    let Payload::Node(node) = payload else {
        unreachable!("non-node handled above");
    };
    let (kind_str, collapsed, params, output) = node_to_serde_parts(node);
    let mut map = serde_json::Map::new();
    map.insert("kind".to_string(), serde_json::Value::String(kind_str));
    map.insert("collapsed".to_string(), serde_json::Value::Bool(collapsed));
    map.insert("width".to_string(), serde_json::json!(node.width));
    map.insert("height".to_string(), serde_json::json!(node.height));
    map.insert(
        "content_scale".to_string(),
        serde_json::json!(node.content_scale),
    );
    map.insert(
        "width_locked".to_string(),
        serde_json::Value::Bool(node.width_locked),
    );
    map.insert(
        "height_locked".to_string(),
        serde_json::Value::Bool(node.height_locked),
    );
    map.insert("params".to_string(), params);
    if let Some(out) = output {
        map.insert(
            "output".to_string(),
            serde_json::to_value(out).expect("serialize output settings"),
        );
    }
    ("node".to_string(), serde_json::Value::Object(map))
}

/// Parses a [`NodePayload`] from JSON (`{ "kind": "...", "params": {...}, ... }`),
/// filling omitted parameter/output fields from [`NodePayload::new`].
pub fn node_from_json(value: serde_json::Value) -> Result<NodePayload, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "node payload must be a JSON object".to_string())?;
    let kind_str = obj
        .get("kind")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "node payload requires non-empty string field `kind`".to_string())?;

    let mut node = if let Some(nk) = NodeKind::parse(kind_str).filter(|k| *k != NodeKind::Custom) {
        let default_node = NodePayload::new(nk);
        let (_, def_collapsed, mut def_params, def_output) = node_to_serde_parts(&default_node);
        if let Some(patch_params) = obj.get("params")
            && !patch_params.is_null()
        {
            json_merge_patch(&mut def_params, patch_params.clone());
        }
        let collapsed = obj
            .get("collapsed")
            .and_then(|v| v.as_bool())
            .unwrap_or(def_collapsed);

        let output: Option<V2OutputSettings> = if nk == NodeKind::ImageOutput {
            let mut out_val =
                serde_json::to_value(def_output.expect("ImageOutput has default output"))
                    .expect("serialize default output");
            if let Some(patch_out) = obj.get("output")
                && !patch_out.is_null()
            {
                json_merge_patch(&mut out_val, patch_out.clone());
            }
            Some(
                serde_json::from_value(out_val)
                    .map_err(|e| format!("invalid `image_output.output`: {e}"))?,
            )
        } else {
            if obj.get("output").is_some_and(|v| !v.is_null()) {
                return Err("unexpected `output` settings on non-sink node".to_string());
            }
            None
        };

        node_from_serde_parts(kind_str, collapsed, def_params, output)
            .map_err(|e| format!("invalid `{kind_str}` node: {e}"))?
    } else {
        if obj.get("output").is_some_and(|v| !v.is_null()) {
            return Err("unexpected `output` settings on non-sink node".to_string());
        }
        let collapsed = obj
            .get("collapsed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let params = obj
            .get("params")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        node_from_serde_parts(kind_str, collapsed, params, None)
            .map_err(|e| format!("invalid custom node `{kind_str}`: {e}"))?
    };

    let width = obj.get("width").and_then(|v| v.as_f64()).map(|v| v as f32);
    let height = obj.get("height").and_then(|v| v.as_f64()).map(|v| v as f32);
    let width_locked = obj
        .get("width_locked")
        .and_then(|v| v.as_bool())
        .unwrap_or(node.width_locked);
    let height_locked = obj
        .get("height_locked")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| {
            if node.kind() == NodeKind::ImageOutput && height.is_some() {
                true
            } else {
                node.height_locked
            }
        });
    let content_scale = obj
        .get("content_scale")
        .and_then(|v| v.as_f64())
        .map(|v| v as f32)
        .unwrap_or(node.content_scale);

    apply_saved_node_frame(
        &mut node,
        width_locked,
        height_locked,
        height_locked,
        width,
        height,
        content_scale,
    );
    Ok(node)
}

/// Builds a default [`Payload`] for any non-asset kind (or `"node:<node_kind>"`).
pub fn default_payload_for_kind(kind: &str) -> Result<Payload, String> {
    let trimmed = kind.trim();
    if let Some(node_kind_str) = trimmed.strip_prefix("node:") {
        let nk = NodeKind::parse(node_kind_str.trim())
            .filter(|k| *k != NodeKind::Custom)
            .ok_or_else(|| format!("unknown built-in node kind `{node_kind_str}`"))?;
        return Ok(Payload::Node(NodePayload::new(nk)));
    }
    let canonical = canonical_kind_name(trimmed);
    match canonical {
        "path" => Ok(Payload::Path(VectorPath::rectangle(120.0, 80.0, 0.0))),
        "text" => Ok(Payload::Text(Text::new(""))),
        "code_block" => Ok(Payload::CodeBlock(CodeBlock::new("", "rust", "snippet.rs"))),
        "markdown" => Ok(Payload::Markdown(Markdown::new("", "note.md"))),
        "bookmark" => Ok(Payload::Bookmark(Bookmark::new(
            "Bookmark",
            Bookmark::DEFAULT_FILL,
            Bookmark::DEFAULT_TEXT_COLOR,
        ))),
        "todo_list" => Ok(Payload::TodoList(TodoList::new())),
        "scheduled_tasks" => Ok(Payload::ScheduledTasks(ScheduledTasks::new())),
        "copy_files" => Ok(Payload::CopyFiles(CopyFiles::new())),
        "ascii_artboard" => Ok(Payload::AsciiArtboard(AsciiArtboard::new())),
        "comic_grid" => Ok(Payload::ComicGrid(ComicGrid::new())),
        "frame" => Ok(Payload::Frame(Frame::new(
            Frame::DEFAULT_WIDTH,
            Frame::DEFAULT_HEIGHT,
        ))),
        "group" => Ok(Payload::Group(Group::new(100.0, 100.0))),
        "line" => Ok(Payload::Line(
            Line::from_endpoints(Vec2::ZERO, Vec2::new(120.0, 0.0), Rgba::BLACK, 2.0).0,
        )),
        "flow" => Ok(Payload::Flow(Flow::new(
            FlowEnd::Canvas(Vec2::ZERO),
            FlowEnd::Canvas(Vec2::new(120.0, 0.0)),
        ))),
        "placeholder" => Ok(Payload::Placeholder(crate::data::Placeholder::new(
            "Damaged object",
        ))),
        "draw" => Ok(Payload::Draw(Draw {
            strokes: vec![DrawStroke {
                points: vec![Vec2::ZERO, Vec2::new(1.0, 0.0)],
                color: Rgba::BLACK,
                width: 2.0,
                dashed: false,
                dash_length: 6.0,
                dash_gap: 6.0,
            }],
            size: Vec2::new(1.0, 1.0),
            default_stroke: Rgba::BLACK,
            default_width: 2.0,
            default_dashed: false,
            default_dash_length: 6.0,
            default_dash_gap: 6.0,
        })),
        "image" | "animated_image" | "svg" => Err(format!(
            "kind `{canonical}` requires asset bytes; use `add_{canonical}` or supply an existing `asset` sha256"
        )),
        "node" => Err("kind `node` requires `data.kind` (or use `node:<node_kind>`)".to_string()),
        other => Err(format!("unknown object kind `{other}`")),
    }
}

/// Constructs a [`Payload`] from `kind` and partial/full `data` JSON.
///
/// Missing fields fall back to [`default_payload_for_kind`].
pub fn payload_from_kind_and_json(
    kind: &str,
    data: serde_json::Value,
    document: &Document,
) -> Result<Payload, String> {
    let trimmed = kind.trim();
    if let Some(node_kind_str) = trimmed.strip_prefix("node:") {
        let mut obj = match data {
            serde_json::Value::Null => serde_json::Map::new(),
            serde_json::Value::Object(m) => m,
            other => {
                return Err(format!("expected JSON object for `data`, got {other}"));
            }
        };
        obj.entry("kind".to_string())
            .or_insert_with(|| serde_json::Value::String(node_kind_str.trim().to_string()));
        return node_from_json(serde_json::Value::Object(obj)).map(Payload::Node);
    }

    let canonical = canonical_kind_name(trimmed);
    if canonical == "node" {
        return node_from_json(data).map(Payload::Node);
    }

    if matches!(canonical, "image" | "animated_image" | "svg") {
        let mut base = if canonical == "image" {
            serde_json::json!({
                "width": 100.0,
                "height": 100.0,
                "opacity": 1.0
            })
        } else if canonical == "animated_image" {
            serde_json::json!({
                "width": 100.0,
                "height": 100.0,
                "opacity": 1.0,
                "playing": true,
                "current_frame": 0
            })
        } else {
            serde_json::json!({
                "width": 100.0,
                "height": 100.0,
                "color": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 },
                "preserve_colors": true
            })
        };
        if !data.is_null() {
            json_merge_patch(&mut base, data);
        }
        return non_node_parts_to_payload(canonical, base, document);
    }

    if canonical == "flow" {
        let Payload::Flow(default_flow) = default_payload_for_kind(canonical)? else {
            unreachable!("flow default");
        };
        let mut base = crate::flow_to_json(document, &default_flow);
        if !data.is_null() {
            crate::flow_json_merge_patch(&mut base, data);
        }
        return crate::flow_from_json(document, base).map(Payload::Flow);
    }

    let default_payload = default_payload_for_kind(canonical)?;
    let (_, mut base) = payload_to_json(&default_payload);
    if !data.is_null() {
        if !data.is_object() {
            return Err(format!("expected JSON object for `{canonical}` data"));
        }
        json_merge_patch(&mut base, data);
    }
    non_node_parts_to_payload(canonical, base, document)
}

/// Applies a partial JSON merge patch to an existing [`Payload`].
pub fn patch_existing_payload(
    existing: &Payload,
    patch: serde_json::Value,
    document: &Document,
) -> Result<Payload, String> {
    if !patch.is_object() {
        return Err("patch must be a JSON object".to_string());
    }
    if matches!(existing, Payload::Group(_)) {
        return Err(
            "cannot patch group payload directly; use set_size, make_clipping_mask, or release_clipping_mask"
                .to_string(),
        );
    }
    if let Payload::Flow(flow) = existing {
        let mut base = crate::flow_to_json(document, flow);
        crate::flow_json_merge_patch(&mut base, patch);
        return crate::flow_from_json(document, base).map(Payload::Flow);
    }
    let (kind, mut base) = payload_to_json(existing);
    if let Payload::Node(node) = existing {
        if let Some(patch_kind) = patch.get("kind").and_then(|v| v.as_str()) {
            let expected = match &node.params {
                crate::NodeParams::Custom(c) => c.type_id.as_str(),
                _ => node.kind().as_str(),
            };
            let normalized_patch = patch_kind.strip_prefix("plugin:").unwrap_or(patch_kind);
            let normalized_expected = expected.strip_prefix("plugin:").unwrap_or(expected);
            if normalized_patch != normalized_expected {
                return Err(format!(
                    "cannot change node kind from `{expected}` to `{patch_kind}`"
                ));
            }
        }
        json_merge_patch(&mut base, patch);
        return node_from_json(base).map(Payload::Node);
    }

    json_merge_patch(&mut base, patch);
    non_node_parts_to_payload(&kind, base, document)
}

/// Serializable socket metadata for CLI/AI introspection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SocketInfo {
    pub key: String,
    pub ty: SocketType,
    pub dir: SocketDir,
    pub multi: bool,
    pub mask: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handle_tag: Option<String>,
}

/// Serializable transform summary for CLI/AI introspection.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TransformInspect {
    pub position: [f32; 2],
    pub rotation: f32,
    pub scale: [f32; 2],
}

/// Detailed inspection record for one canvas object.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ObjectInspect {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub parent_key: Option<String>,
    pub z_index: i32,
    pub transform: TransformInspect,
    pub bounds: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub meta: BTreeMap<String, serde_json::Value>,
    pub sockets: Vec<SocketInfo>,
}

/// Serializable graph wire record using persistent object keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WireInspect {
    pub from_key: String,
    pub from_socket: String,
    pub to_key: String,
    pub to_socket: String,
}

/// Full inspection snapshot of a [`Document`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DocumentInspect {
    pub objects: usize,
    pub nodes: usize,
    pub connections: usize,
    pub assets: usize,
    pub meta: BTreeMap<String, serde_json::Value>,
    pub items: Vec<ObjectInspect>,
    pub wires: Vec<WireInspect>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flows: Vec<FlowInspect>,
}

/// Catalog description for one built-in [`NodeKind`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NodeCatalogEntry {
    pub kind: String,
    pub category: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subcategory: Option<String>,
    pub label: String,
    pub default_params: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_defaults: Option<serde_json::Value>,
    pub sockets: Vec<SocketInfo>,
}

fn sockets_for_payload(payload: &Payload) -> Vec<SocketInfo> {
    crate::data::socket_defs(payload)
        .iter()
        .map(|def| SocketInfo {
            key: def.key.as_str().to_string(),
            ty: def.ty,
            dir: def.dir,
            multi: def.multi,
            mask: def.mask,
            handle_tag: def.handle_tag.map(|tag| tag.as_str().to_string()),
        })
        .collect()
}

/// Builds a serializable [`ObjectInspect`] for a live object.
pub fn inspect_object(doc: &Document, id: ObjectId, include_data: bool) -> Option<ObjectInspect> {
    let obj = doc.object(id)?;
    let payload = doc.object_payload(id)?;
    let parent_key = obj
        .parent()
        .and_then(|pid| doc.object(pid).map(|p| p.key().to_string()));
    let transform = obj.transform();
    let bounds = doc
        .world_aabb(id)
        .map(|a| [a.min.x, a.min.y, a.max.x, a.max.y]);
    let kind = match &payload {
        Payload::Node(node) => format!("node:{}", node.kind().as_str()),
        other => payload_kind(other).to_string(),
    };
    let data = if include_data {
        Some(match &payload {
            Payload::Flow(flow) => crate::flow_to_json(doc, flow),
            other => payload_to_json(other).1,
        })
    } else {
        None
    };
    let sockets = sockets_for_payload(&payload);
    Some(ObjectInspect {
        key: obj.key().to_string(),
        name: obj.name().to_string(),
        kind,
        parent_key,
        z_index: obj.z_index(),
        transform: TransformInspect {
            position: [transform.translation.x, transform.translation.y],
            rotation: transform.rotation,
            scale: [transform.scale.x, transform.scale.y],
        },
        bounds,
        data,
        meta: obj.meta().clone(),
        sockets,
    })
}

/// Builds a serializable [`DocumentInspect`] across all live objects and wires.
pub fn inspect_document(doc: &Document, include_data: bool) -> DocumentInspect {
    let mut nodes = 0usize;
    let mut items = Vec::new();
    for id in doc.stack_order() {
        if matches!(doc.object_payload(id), Some(Payload::Node(_))) {
            nodes += 1;
        }
        if let Some(item) = inspect_object(doc, id, include_data) {
            items.push(item);
        }
    }
    let mut raw_conns: Vec<_> = doc.iter_connections().collect();
    raw_conns.sort_by_key(|(cid, _)| (cid.index(), cid.generation()));
    let mut wires = Vec::with_capacity(raw_conns.len());
    for (_, conn) in raw_conns {
        let Some(from_key) = doc.object(conn.from_object).map(|o| o.key().to_string()) else {
            continue;
        };
        let Some(to_key) = doc.object(conn.to_object).map(|o| o.key().to_string()) else {
            continue;
        };
        wires.push(WireInspect {
            from_key,
            from_socket: conn.from_socket.as_str().to_string(),
            to_key,
            to_socket: conn.to_socket.as_str().to_string(),
        });
    }
    DocumentInspect {
        objects: doc.object_count(),
        nodes,
        connections: doc.connection_count(),
        assets: doc.asset_count(),
        meta: doc.meta().clone(),
        items,
        wires,
        flows: inspect_flows(doc),
    }
}

/// Pointer spot of an [`FlowEndInspect`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FlowPointerInspect {
    pub u: f32,
    pub v: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One end of a flow as an AI-readable reference (no payload data).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum FlowEndInspect {
    Object {
        key: String,
        name: String,
        kind: String,
        /// Stored anchor spec (`"auto4"`, `"auto8"`, `"ne"`, `"free:u,v"`).
        anchor: String,
        /// Side the curve attaches to after auto-resolution (`"n"`, `"se"`, or `"free"`).
        side: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pointer: Option<FlowPointerInspect>,
    },
    Point {
        point: [f32; 2],
    },
}

/// Relationship edge drawn by a flow object.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FlowInspect {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// `"forward"`, `"backward"`, `"both"`, or `"none"`, from the arrowheads.
    pub direction: &'static str,
    pub from: FlowEndInspect,
    pub to: FlowEndInspect,
}

fn flow_side_name(port_uv: Vec2) -> &'static str {
    crate::data::Compass8::ALL
        .into_iter()
        .find(|side| {
            let uv = side.uv();
            (uv.x - port_uv.x).abs() < 1e-4 && (uv.y - port_uv.y).abs() < 1e-4
        })
        .map_or("free", |side| side.as_str())
}

/// Every flow in back-to-front order as a relationship graph keyed by object keys.
pub fn inspect_flows(doc: &Document) -> Vec<FlowInspect> {
    let mut flows = Vec::new();
    for id in doc.flow_ids() {
        let (Some(object), Some(Payload::Flow(flow))) =
            (doc.object(id), doc.object_payload_ref(id))
        else {
            continue;
        };
        let Some(geometry) = doc.resolve_flow(id) else {
            continue;
        };
        let end_inspect = |side: crate::data::FlowSide| {
            let endpoint = geometry.endpoint(side);
            match flow.end(side) {
                crate::data::FlowEnd::Object {
                    target,
                    anchor,
                    pointer,
                } => {
                    let target_obj = doc.object(*target);
                    FlowEndInspect::Object {
                        key: target_obj.map(|o| o.key().to_string()).unwrap_or_default(),
                        name: target_obj.map(|o| o.name().to_string()).unwrap_or_default(),
                        kind: doc
                            .object_payload_ref(*target)
                            .map_or("", payload_kind)
                            .to_string(),
                        anchor: anchor.spec(),
                        side: flow_side_name(endpoint.port_uv).to_string(),
                        pointer: pointer.as_ref().map(|p| FlowPointerInspect {
                            u: p.u,
                            v: p.v,
                            note: p.note.as_deref().map(str::to_owned),
                        }),
                    }
                }
                crate::data::FlowEnd::Canvas(_) => FlowEndInspect::Point {
                    point: [endpoint.point.x, endpoint.point.y],
                },
            }
        };
        flows.push(FlowInspect {
            key: object.key().to_string(),
            label: flow.label.as_deref().map(str::to_owned),
            direction: match (flow.arrow_start, flow.arrow_end) {
                (false, true) => "forward",
                (true, false) => "backward",
                (true, true) => "both",
                (false, false) => "none",
            },
            from: end_inspect(crate::data::FlowSide::Start),
            to: end_inspect(crate::data::FlowSide::End),
        });
    }
    flows
}

fn flow_end_text(end: &FlowEndInspect) -> String {
    match end {
        FlowEndInspect::Object {
            key,
            name,
            kind,
            side,
            pointer,
            ..
        } => {
            let mut text = format!("{key} {name:?} ({kind}) .{}", side.to_uppercase());
            if let Some(p) = pointer {
                text.push_str(&format!(" @({:.2},{:.2})", p.u, p.v));
                if let Some(note) = &p.note {
                    text.push_str(&format!(" {note:?}"));
                }
            }
            text
        }
        FlowEndInspect::Point { point } => format!("({:.0},{:.0})", point[0], point[1]),
    }
}

/// Token-light text form of [`inspect_flows`], one relationship per line:
/// `flow k_f1 "calls": k_a "Login" (text) .E --> k_b "Shot" (image) .W @(0.32,0.61) "Submit"`.
pub fn flows_text(flows: &[FlowInspect]) -> String {
    let mut out = String::new();
    for flow in flows {
        let arrow = match flow.direction {
            "forward" => "-->",
            "backward" => "<--",
            "both" => "<->",
            _ => "---",
        };
        out.push_str(&format!("flow {}", flow.key));
        if let Some(label) = &flow.label {
            out.push_str(&format!(" {label:?}"));
        }
        out.push_str(&format!(
            ": {} {arrow} {}\n",
            flow_end_text(&flow.from),
            flow_end_text(&flow.to)
        ));
    }
    out
}

/// Lists every built-in [`NodeKind`] in [`NodeKind::ALL`] with default params, output defaults, and sockets.
pub fn node_catalog() -> Vec<NodeCatalogEntry> {
    NodeKind::ALL
        .into_iter()
        .map(|nk| {
            let node = NodePayload::new(nk);
            let (_, _, default_params, output) = node_to_serde_parts(&node);
            let output_defaults =
                output.map(|o| serde_json::to_value(o).expect("serialize output"));
            let sockets = sockets_for_payload(&Payload::Node(node));
            NodeCatalogEntry {
                kind: nk.as_str().to_string(),
                category: nk.category().as_str().to_string(),
                subcategory: nk.subcategory().map(|s| s.as_str().to_string()),
                label: nk.default_title().to_string(),
                default_params,
                output_defaults,
                sockets,
            }
        })
        .collect()
}

/// Decodes standard (`+/`) or URL-safe (`-_`) Base64 bytes (whitespace ignored, `=` padding optional).
pub(crate) fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut clean: Vec<u8> = Vec::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        clean.push(b);
    }
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    let mut pad = 0usize;
    while clean.last() == Some(&b'=') {
        clean.pop();
        pad += 1;
        if pad > 2 {
            return Err("invalid base64 padding".to_string());
        }
    }
    if clean.len() % 4 == 1 {
        return Err("invalid base64 length".to_string());
    }

    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }

    let mut out = Vec::with_capacity((clean.len() * 3) / 4);
    let mut i = 0;
    while i + 4 <= clean.len() {
        let a = val(clean[i]).ok_or_else(|| "invalid base64 character".to_string())?;
        let b = val(clean[i + 1]).ok_or_else(|| "invalid base64 character".to_string())?;
        let c = val(clean[i + 2]).ok_or_else(|| "invalid base64 character".to_string())?;
        let d = val(clean[i + 3]).ok_or_else(|| "invalid base64 character".to_string())?;
        out.push((a << 2) | (b >> 4));
        out.push((b << 4) | (c >> 2));
        out.push((c << 6) | d);
        i += 4;
    }
    match clean.len() - i {
        0 => {}
        2 => {
            let a = val(clean[i]).ok_or_else(|| "invalid base64 character".to_string())?;
            let b = val(clean[i + 1]).ok_or_else(|| "invalid base64 character".to_string())?;
            out.push((a << 2) | (b >> 4));
        }
        3 => {
            let a = val(clean[i]).ok_or_else(|| "invalid base64 character".to_string())?;
            let b = val(clean[i + 1]).ok_or_else(|| "invalid base64 character".to_string())?;
            let c = val(clean[i + 2]).ok_or_else(|| "invalid base64 character".to_string())?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        }
        _ => unreachable!(),
    }
    Ok(out)
}

// Keep PayloadId referenced for potential future schema expansions without dead-code noise.
#[allow(dead_code)]
fn _assert_payload_id(_: PayloadId) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeParams;
    use crate::math::Transform2D;

    #[test]
    fn round_trip_every_non_asset_payload_and_every_built_in_node() {
        let doc = Document::new();
        for kind in [
            "path",
            "text",
            "code_block",
            "markdown",
            "bookmark",
            "todo_list",
            "scheduled_tasks",
            "copy_files",
            "ascii_artboard",
            "comic_grid",
            "frame",
            "group",
            "draw",
            "line",
        ] {
            let payload = payload_from_kind_and_json(kind, serde_json::json!({}), &doc)
                .unwrap_or_else(|e| panic!("default `{kind}` failed: {e}"));
            assert_eq!(payload_kind(&payload), kind);
            let (out_kind, json) = payload_to_json(&payload);
            assert_eq!(out_kind, kind);
            let decoded = payload_from_kind_and_json(&out_kind, json, &doc)
                .unwrap_or_else(|e| panic!("round-trip `{kind}` failed: {e}"));
            assert_eq!(decoded, payload, "mismatch for kind `{kind}`");
        }

        for nk in NodeKind::ALL {
            let spec = format!("node:{}", nk.as_str());
            let payload = payload_from_kind_and_json(&spec, serde_json::json!({}), &doc)
                .unwrap_or_else(|e| panic!("node `{spec}` failed: {e}"));
            let (out_kind, json) = payload_to_json(&payload);
            assert_eq!(out_kind, "node");
            let decoded = payload_from_kind_and_json("node", json, &doc)
                .unwrap_or_else(|e| panic!("node round-trip `{spec}` failed: {e}"));
            assert_eq!(decoded, payload, "mismatch for node `{spec}`");
        }
    }

    #[test]
    fn partial_patch_works_for_text_path_and_nodes() {
        let mut doc = Document::new();
        let text = payload_from_kind_and_json(
            "text",
            serde_json::json!({ "content": "Hello", "font_size": 18.0 }),
            &doc,
        )
        .unwrap();
        let patched_text = patch_existing_payload(
            &text,
            serde_json::json!({ "content": "World", "italic": true }),
            &doc,
        )
        .unwrap();
        let Payload::Text(t) = patched_text else {
            panic!("expected text");
        };
        assert_eq!(t.content.as_ref(), "World");
        assert!(t.italic);
        assert!((t.font_size - 18.0).abs() < 1e-5);

        let levels = payload_from_kind_and_json(
            "node:levels",
            serde_json::json!({ "params": { "gamma": 1.8 } }),
            &doc,
        )
        .unwrap();
        let patched_levels = patch_existing_payload(
            &levels,
            serde_json::json!({ "collapsed": true, "params": { "in_black": 0.1 } }),
            &doc,
        )
        .unwrap();
        let Payload::Node(n) = patched_levels else {
            panic!("expected node");
        };
        assert!(n.collapsed);
        match n.params {
            NodeParams::Levels {
                in_black, gamma, ..
            } => {
                assert!((in_black - 0.1).abs() < 1e-5);
                assert!((gamma - 1.8).abs() < 1e-5);
            }
            other => panic!("unexpected params {other:?}"),
        }

        let sink = payload_from_kind_and_json(
            "node:image_output",
            serde_json::json!({
                "height": 320.0,
                "output": { "auto": { "enabled": false }, "format": "tiff" }
            }),
            &doc,
        )
        .unwrap();
        let Payload::Node(sink_node) = &sink else {
            panic!("expected sink");
        };
        assert!(sink_node.height_locked);
        assert!((sink_node.height - 320.0).abs() < 1e-5);
        match &sink_node.params {
            NodeParams::ImageOutput(settings) => {
                assert!(!settings.auto_enabled);
                assert_eq!(settings.format, crate::OutputImageFormat::Tiff);
            }
            other => panic!("expected ImageOutput, got {other:?}"),
        }

        let img_id = doc
            .add_image("pic", 64.0, 48.0, b"png-bytes", Transform2D::IDENTITY, None)
            .unwrap();
        let img_payload = doc.object_payload(img_id).unwrap();
        let patched_img = patch_existing_payload(
            &img_payload,
            serde_json::json!({ "opacity": 0.5, "url": "https://example.com" }),
            &doc,
        )
        .unwrap();
        let Payload::Image(img) = patched_img else {
            panic!("expected image");
        };
        assert!((img.opacity - 0.5).abs() < 1e-5);
        assert_eq!(img.url.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn inspect_document_and_node_catalog_capture_structure() {
        let mut doc = Document::new();
        let val = doc
            .add_node(
                "V",
                NodePayload::new(NodeKind::Value),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::Output),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(val, crate::SocketKey::VALUE, out, crate::SocketKey::INPUT)
            .unwrap();

        let report = inspect_document(&doc, true);
        assert_eq!(report.objects, 2);
        assert_eq!(report.nodes, 2);
        assert_eq!(report.connections, 1);
        assert_eq!(report.wires.len(), 1);
        assert!(report.items.iter().all(|i| i.data.is_some()));

        let catalog = node_catalog();
        assert_eq!(catalog.len(), NodeKind::ALL.len());
    }

    #[test]
    fn base64_decoder_handles_standard_urlsafe_and_whitespace() {
        assert_eq!(
            decode_base64("SGVsbG8sIER1Y2t4IQ==").unwrap(),
            b"Hello, Duckx!"
        );
        assert_eq!(decode_base64("SGVs\nbG8\t").unwrap(), b"Hello");
        assert_eq!(decode_base64("-_8").unwrap(), vec![0xfb, 0xff]);
        assert!(decode_base64("a").is_err());
        assert!(decode_base64("ab*d").is_err());
    }
}
