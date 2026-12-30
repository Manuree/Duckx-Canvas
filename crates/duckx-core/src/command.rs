//! JSON-serializable command API for CLI, Python scripting, AI agents, and Command Palette.
//!
//! Commands target objects by their persistent [`crate::Object::key`] rather than
//! ephemeral arena [`crate::ObjectId`]s so scripts stay valid across save/load.
//! Inside [`Session::dispatch_batch`], commands that create objects may bind an
//! alias via `"as": "alias"` and later commands may reference `"$alias"` (or
//! `"$alias[0]"` for multi-object results).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use duckx_geom::{AnchorRef, FillRule, StrokeAlign};
use serde::{Deserialize, Serialize};

use crate::clipboard::ClipboardBundle;
use crate::data::{
    AsciiArtboard, AsciiBannerFont, AsciiBoxStyle, AsciiCharsetKind, AsciiDither, AsciiFill,
    AsciiImageOptions, AsciiLayerKind, AsciiStroke, AsciiTextAlign, CustomNodeData, Document, Flow,
    FlowAnchor, FlowDirection, FlowEnd,
    FlowPointer, FlowSide, Frame, Line, NodeParams, NodePayload, Paint, Payload, Rgba, SocketKey,
    Text, TextAlign, VectorPath, apply_ascii_grid_to_board, draw_arrow, draw_diamond,
    draw_ellipse, draw_filled_rect, draw_line_styled, draw_rect, draw_table_sized,
    draw_tree_template, expand_frame_members, find_ascii_ui_stamp, group_tight_aabb,
    image_bytes_to_ascii_grid, is_frame, is_node_group, stamp_ascii_banner, stamp_ascii_ui,
};
use crate::math::{Aabb, Transform2D, Vec2};
use crate::ops::{
    AddFlow, AddObject, AlignKind, AlignObjectIds, AlignPathPoints, AlignTarget, ApplyPayloads,
    ApplyTransforms, ConnectSockets, DeleteObjectIds, DeletePathPoints, DisconnectSockets,
    DissolveReroute, DistributeKind, DistributeObjectIds, DistributePathPoints, DuplicateNodesWithWires,
    DuplicateObjectIds, GroupNodes, GroupObjects, GroupObjectsNamed, ImportSharedNodes,
    MakeClippingMask, MakeClippingMaskNamed,
    MakeCompoundPath, MergePathPoints, NewObject, NudgeObjectIds, OpResult, OutlineStroke,
    PasteObjects, PastePathSubpaths, PathfinderApply, PathfinderOp, PlaceNodeOnWire,
    ReleaseClippingMask, ReleaseCompoundPath, RemoveBlendLayer, RenameObject, ReorderBlendLayer,
    ReorderObjectIds, ReplaceImageBytes, ReplaceImageItem, RerouteBundleSpec, RewireSocket,
    SetDocumentMeta, SetFlowEnd, SetNode, SetObjectMeta, SetObjectSize, SetObjectUrl, SetParents,
    SetPathFillRule, SpliceReroutesOnWires, StackMove, TransformPathPoints, UngroupObjects,
};
use crate::schema::{
    decode_base64, node_from_json, patch_existing_payload, payload_from_kind_and_json,
};
use crate::session::Session;
use crate::share::decode_node_share_code;
use crate::{ConnectionId, ObjectId};

/// Alignment axis parameter for [`Command::AlignByKeys`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignKindParam {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
}

impl From<AlignKindParam> for AlignKind {
    fn from(value: AlignKindParam) -> Self {
        match value {
            AlignKindParam::Left => Self::Left,
            AlignKindParam::CenterH => Self::CenterH,
            AlignKindParam::Right => Self::Right,
            AlignKindParam::Top => Self::Top,
            AlignKindParam::CenterV => Self::CenterV,
            AlignKindParam::Bottom => Self::Bottom,
        }
    }
}

/// Alignment target mode for [`Command::AlignByKeys`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignTargetParam {
    #[default]
    Auto,
    Selection,
    KeyObject,
    ParentFrame,
}

/// Distribution axis parameter for [`Command::DistributeByKeys`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistributeKindParam {
    Horizontal,
    Vertical,
}

impl From<DistributeKindParam> for DistributeKind {
    fn from(value: DistributeKindParam) -> Self {
        match value {
            DistributeKindParam::Horizontal => Self::Horizontal,
            DistributeKindParam::Vertical => Self::Vertical,
        }
    }
}

/// Z-order movement parameter for [`Command::ReorderByKeys`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackMoveParam {
    Front,
    Forward,
    Backward,
    Back,
}

impl From<StackMoveParam> for StackMove {
    fn from(value: StackMoveParam) -> Self {
        match value {
            StackMoveParam::Front => Self::Front,
            StackMoveParam::Forward => Self::Forward,
            StackMoveParam::Backward => Self::Backward,
            StackMoveParam::Back => Self::Back,
        }
    }
}

/// Vector boolean / pathfinder operation for [`Command::Pathfinder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathfinderOpParam {
    Unite,
    Subtract,
    Intersect,
    Exclude,
    Divide,
    Trim,
    Merge,
    Crop,
}

impl From<PathfinderOpParam> for PathfinderOp {
    fn from(value: PathfinderOpParam) -> Self {
        match value {
            PathfinderOpParam::Unite => Self::Unite,
            PathfinderOpParam::Subtract => Self::Subtract,
            PathfinderOpParam::Intersect => Self::Intersect,
            PathfinderOpParam::Exclude => Self::Exclude,
            PathfinderOpParam::Divide => Self::Divide,
            PathfinderOpParam::Trim => Self::Trim,
            PathfinderOpParam::Merge => Self::Merge,
            PathfinderOpParam::Crop => Self::Crop,
        }
    }
}

/// Parent assignment entry for [`Command::SetParents`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParentChange {
    pub key: String,
    #[serde(default)]
    pub parent_key: Option<String>,
}

/// One end of a flow for [`Command::AddFlow`] and [`Command::SetFlowEnd`].
///
/// `{"key": "$card", "anchor": "auto8", "pointer": {"u": 0.3, "v": 0.6, "note": "Submit"}}`
/// attaches to an object; `{"point": [x, y]}` leaves the end loose on the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FlowEndSpec {
    Object {
        key: String,
        /// `"auto4"` (default), `"auto8"`, a side (`"n"`, `"ne"`, ...), `"free:u,v"`, or `{"free": [u, v]}`.
        #[serde(default)]
        anchor: Option<serde_json::Value>,
        #[serde(default)]
        pointer: Option<FlowPointerSpec>,
    },
    Point {
        point: [f32; 2],
    },
}

/// Spot inside a flow target, normalized `0..1` from its top-left corner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowPointerSpec {
    pub u: f32,
    pub v: f32,
    #[serde(default)]
    pub note: Option<String>,
}

fn flow_anchor_from_value(value: Option<&serde_json::Value>) -> Result<FlowAnchor, String> {
    let Some(value) = value else {
        return Ok(FlowAnchor::default());
    };
    if let Some(spec) = value.as_str() {
        return FlowAnchor::parse_spec(spec).ok_or_else(|| format!("invalid flow anchor `{spec}`"));
    }
    if let Some([u, v]) = value
        .get("free")
        .and_then(|free| free.as_array())
        .and_then(|uv| <&[serde_json::Value; 2]>::try_from(uv.as_slice()).ok())
        && let (Some(u), Some(v)) = (u.as_f64(), v.as_f64())
    {
        return Ok(FlowAnchor::free(u as f32, v as f32));
    }
    Err(format!("invalid flow anchor `{value}`"))
}

fn resolve_flow_end(
    session: &Session,
    spec: &FlowEndSpec,
    origin: Vec2,
    aliases: &HashMap<String, Vec<String>>,
) -> Result<FlowEnd, String> {
    match spec {
        FlowEndSpec::Point { point } => {
            if !point[0].is_finite() || !point[1].is_finite() {
                return Err("flow point must be finite".to_string());
            }
            Ok(FlowEnd::Canvas(Vec2::new(
                point[0] - origin.x,
                point[1] - origin.y,
            )))
        }
        FlowEndSpec::Object {
            key,
            anchor,
            pointer,
        } => {
            let target = require_object(session, key, aliases)?;
            if !session.document().is_flow_target(target) {
                return Err(format!("object `{key}` cannot host a flow end"));
            }
            let pointer = match pointer {
                Some(p) if !p.u.is_finite() || !p.v.is_finite() => {
                    return Err("flow pointer u/v must be finite".to_string());
                }
                Some(p) => Some(
                    FlowPointer::new(p.u, p.v).with_note(
                        p.note
                            .as_deref()
                            .map(str::trim)
                            .filter(|n| !n.is_empty())
                            .map(Into::into),
                    ),
                ),
                None => None,
            };
            Ok(FlowEnd::Object {
                target,
                anchor: flow_anchor_from_value(anchor.as_ref())?,
                pointer,
            })
        }
    }
}

/// Serializable high-level edit command executable against a [`Session`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTargetRef {
    pub to_key: String,
    pub to_socket: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Generic creation for any payload kind (`"path"`, `"text"`, `"frame"`, `"markdown"`,
    /// `"code_block"`, `"bookmark"`, `"color_palette"`, `"todo_list"`, `"scheduled_tasks"`, `"copy_files"`,
    /// `"ascii_artboard"`, `"comic_grid"`, `"line"`, `"draw"`, `"group"`, `"node"`, `"node:<kind>"`).
    AddObject {
        name: String,
        kind: String,
        #[serde(default)]
        data: serde_json::Value,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_one")]
        scale_x: f32,
        #[serde(default = "default_one")]
        scale_y: f32,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    /// Creates a `VectorPath` directly from an SVG path `d` string (cubics, quadratics, arcs,
    /// multiple subpaths). Local coordinates are shifted to origin `(0, 0)` while `translation`
    /// is adjusted so world placement is exact.
    AddPath {
        name: String,
        d: String,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        fill_rule: FillRule,
        #[serde(default)]
        corner_radius: f32,
        #[serde(default)]
        fill: Option<Paint>,
        #[serde(default)]
        stroke: Option<Paint>,
        #[serde(default)]
        stroke_width: f32,
        #[serde(default)]
        stroke_align: StrokeAlign,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    AddRect {
        name: String,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        corner_radius: f32,
        #[serde(default)]
        fill: Option<Paint>,
        #[serde(default)]
        stroke: Option<Paint>,
        #[serde(default)]
        stroke_width: f32,
        #[serde(default)]
        stroke_align: StrokeAlign,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    AddEllipse {
        name: String,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        fill: Option<Paint>,
        #[serde(default)]
        stroke: Option<Paint>,
        #[serde(default)]
        stroke_width: f32,
        #[serde(default)]
        stroke_align: StrokeAlign,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    AddPolygon {
        name: String,
        sides: u32,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        fill: Option<Paint>,
        #[serde(default)]
        stroke: Option<Paint>,
        #[serde(default)]
        stroke_width: f32,
        #[serde(default)]
        stroke_align: StrokeAlign,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    AddLine {
        name: String,
        from: [f32; 2],
        to: [f32; 2],
        #[serde(default)]
        stroke: Option<Rgba>,
        #[serde(default = "default_line_stroke_width")]
        stroke_width: f32,
        #[serde(default)]
        arrow_start: bool,
        #[serde(default)]
        arrow_end: bool,
        #[serde(default)]
        stroke_dashed: bool,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    /// Smooth connector drawn above objects. `direction` is `"forward"` (default),
    /// `"backward"`, `"both"`, or `"none"`. `style` uses the flow `style` JSON fields
    /// (`stroke`, `stroke_width`, `stroke_dashed`, `stroke_dash_length`, `stroke_dash_gap`,
    /// `arrow_size_ratio`).
    AddFlow {
        #[serde(default = "default_flow_name")]
        name: String,
        from: FlowEndSpec,
        to: FlowEndSpec,
        #[serde(default)]
        direction: Option<FlowDirection>,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        style: Option<serde_json::Value>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    /// Replaces the `"start"` (`"from"`) or `"end"` (`"to"`) of flow `key`.
    SetFlowEnd {
        key: String,
        end: String,
        spec: FlowEndSpec,
    },
    AddText {
        name: String,
        text: String,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default = "default_text_width")]
        width: f32,
        #[serde(default = "default_font_size")]
        font_size: f32,
        #[serde(default)]
        color: Option<Rgba>,
        #[serde(default)]
        fill: Option<Rgba>,
        #[serde(default)]
        align: Option<TextAlign>,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    #[serde(rename = "add_container", alias = "add_frame")]
    AddFrame {
        name: String,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default = "default_frame_width")]
        width: f32,
        #[serde(default = "default_frame_height")]
        height: f32,
        #[serde(default)]
        fill: Option<Rgba>,
        #[serde(default)]
        stroke: Option<Rgba>,
        #[serde(default)]
        stroke_width: Option<f32>,
        #[serde(default)]
        corner_radius: Option<f32>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    AddNode {
        name: String,
        kind: String,
        #[serde(default)]
        params: serde_json::Value,
        #[serde(default)]
        output: Option<serde_json::Value>,
        #[serde(default)]
        collapsed: bool,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    AddCustomNode {
        name: String,
        custom: CustomNodeData,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    AddImage {
        name: String,
        #[serde(default)]
        file_path: Option<String>,
        #[serde(default)]
        bytes_base64: Option<String>,
        #[serde(default)]
        width: Option<f32>,
        #[serde(default)]
        height: Option<f32>,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    AddAnimatedImage {
        name: String,
        #[serde(default)]
        file_path: Option<String>,
        #[serde(default)]
        bytes_base64: Option<String>,
        #[serde(default)]
        width: Option<f32>,
        #[serde(default)]
        height: Option<f32>,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default = "default_true")]
        playing: bool,
        #[serde(default)]
        current_frame: u32,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    AddSvg {
        name: String,
        #[serde(default)]
        file_path: Option<String>,
        #[serde(default)]
        svg: Option<String>,
        #[serde(default)]
        bytes_base64: Option<String>,
        #[serde(default = "default_svg_extent")]
        width: f32,
        #[serde(default = "default_svg_extent")]
        height: f32,
        #[serde(default)]
        color: Option<Rgba>,
        #[serde(default = "default_true")]
        preserve_colors: bool,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    PatchObject {
        key: String,
        patch: serde_json::Value,
    },
    SetTransform {
        key: String,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        rotation: Option<f32>,
        #[serde(default)]
        scale_x: Option<f32>,
        #[serde(default)]
        scale_y: Option<f32>,
    },
    SetSize {
        key: String,
        width: f32,
        height: f32,
    },
    SetUrl {
        key: String,
        #[serde(default)]
        url: Option<String>,
    },
    SetParents {
        changes: Vec<ParentChange>,
    },
    ReplaceImage {
        key: String,
        #[serde(default)]
        file_path: Option<String>,
        #[serde(default)]
        bytes_base64: Option<String>,
        #[serde(default)]
        width: Option<f32>,
        #[serde(default)]
        height: Option<f32>,
    },
    DeleteByKeys {
        keys: Vec<String>,
    },
    CopyByKeys {
        keys: Vec<String>,
        #[serde(default)]
        out_path: Option<String>,
    },
    CutByKeys {
        keys: Vec<String>,
        #[serde(default)]
        out_path: Option<String>,
    },
    Paste {
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        offset_x: Option<f32>,
        #[serde(default)]
        offset_y: Option<f32>,
        #[serde(default)]
        in_place: bool,
        #[serde(default)]
        from_path: Option<String>,
        #[serde(default)]
        bundle_base64: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    DuplicateByKeys {
        keys: Vec<String>,
        #[serde(default)]
        offset_x: Option<f32>,
        #[serde(default)]
        offset_y: Option<f32>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    DuplicateNodesWithWires {
        keys: Vec<String>,
        #[serde(default)]
        offset_x: Option<f32>,
        #[serde(default)]
        offset_y: Option<f32>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    GroupByKeys {
        keys: Vec<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    UngroupByKey {
        key: String,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    MakeClippingMask {
        keys: Vec<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    ReleaseClippingMask {
        key: String,
    },
    ReorderByKeys {
        keys: Vec<String>,
        movement: StackMoveParam,
    },
    AlignByKeys {
        keys: Vec<String>,
        kind: AlignKindParam,
        #[serde(default)]
        target: AlignTargetParam,
        #[serde(default)]
        key_object: Option<String>,
    },
    DistributeByKeys {
        keys: Vec<String>,
        kind: DistributeKindParam,
    },
    NudgeByKeys {
        keys: Vec<String>,
        dx: f32,
        dy: f32,
    },
    Pathfinder {
        op: PathfinderOpParam,
        keys: Vec<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    MakeCompoundPath {
        keys: Vec<String>,
        #[serde(default)]
        fill_rule: FillRule,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    ReleaseCompoundPath {
        key: String,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    OutlineStroke {
        keys: Vec<String>,
    },
    SetPathFillRule {
        key: String,
        fill_rule: FillRule,
    },
    MergePathPoints {
        key: String,
        points: Vec<AnchorRef>,
    },
    AlignPathPoints {
        key: String,
        points: Vec<AnchorRef>,
        kind: AlignKindParam,
        #[serde(default)]
        key_point: Option<AnchorRef>,
    },
    DistributePathPoints {
        key: String,
        points: Vec<AnchorRef>,
        kind: DistributeKindParam,
    },
    TransformPathPoints {
        key: String,
        points: Vec<AnchorRef>,
        #[serde(default)]
        pivot: Option<[f32; 2]>,
        #[serde(default = "default_unit_scale")]
        scale: [f32; 2],
        #[serde(default)]
        rotation: f32,
        #[serde(default)]
        translation: [f32; 2],
    },
    DeletePathPoints {
        key: String,
        points: Vec<AnchorRef>,
    },
    PastePathSubpaths {
        key: String,
        subpaths: Vec<duckx_geom::SubPath>,
    },
    MoveByKey {
        key: String,
        x: f32,
        y: f32,
    },
    RenameByKey {
        key: String,
        name: String,
    },
    SetObjectMeta {
        key: String,
        meta_key: String,
        #[serde(default)]
        value: Option<serde_json::Value>,
    },
    SetDocumentMeta {
        meta_key: String,
        #[serde(default)]
        value: Option<serde_json::Value>,
    },
    ConnectByKeys {
        from_key: String,
        from_socket: String,
        to_key: String,
        to_socket: String,
    },
    RewireByKeys {
        from_key: String,
        from_socket: String,
        to_key: String,
        to_socket: String,
    },
    DisconnectByKeys {
        to_key: String,
        to_socket: String,
        #[serde(default)]
        from_key: Option<String>,
        #[serde(default)]
        from_socket: Option<String>,
    },
    GroupNodesByKeys {
        keys: Vec<String>,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    PlaceNodeOnWire {
        name: String,
        kind: String,
        #[serde(default)]
        params: serde_json::Value,
        to_key: String,
        to_socket: String,
        #[serde(default)]
        from_key: Option<String>,
        #[serde(default)]
        from_socket: Option<String>,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    DissolveReroute {
        key: String,
    },
    BundleWiresWithReroute {
        from_key: String,
        from_socket: String,
        #[serde(default)]
        targets: Vec<WireTargetRef>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    SelectByKeys {
        keys: Vec<String>,
    },
    Undo,
    Redo,
    BeginTransaction {
        #[serde(default)]
        label: Option<String>,
    },
    CommitTransaction,
    AbortTransaction,
    PlaceRelative {
        key: String,
        anchor_key: String,
        relation: RelativePlacement,
        #[serde(default)]
        gap: f32,
        #[serde(default)]
        align: CrossAlign,
    },
    StackLayout {
        keys: Vec<String>,
        direction: StackDirection,
        #[serde(default)]
        gap: f32,
        #[serde(default)]
        align: CrossAlign,
        #[serde(default)]
        padding: f32,
        #[serde(default, rename = "container_key", alias = "frame_key")]
        frame_key: Option<String>,
        #[serde(default, rename = "fit_container", alias = "fit_frame")]
        fit_frame: bool,
    },
    ImportShareCode {
        code: String,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    RemoveBlendLayer {
        key: String,
        index: usize,
    },
    ReorderBlendLayer {
        key: String,
        from_index: usize,
        to_index: usize,
    },
    SetComicPanelFill {
        key: String,
        leaf_id: u32,
        #[serde(default)]
        fill: Option<Rgba>,
    },
    /// Converts an image file or canvas image object into an `AsciiArtboard`.
    AsciiImageConvert {
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        image_key: Option<String>,
        #[serde(default)]
        target_key: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        parent_key: Option<String>,
        #[serde(default)]
        charset: Option<AsciiCharsetKind>,
        #[serde(default)]
        custom_chars: Option<String>,
        #[serde(default)]
        dither: Option<AsciiDither>,
        #[serde(default)]
        width: Option<usize>,
        #[serde(default)]
        height: Option<usize>,
        #[serde(default)]
        brightness: Option<f32>,
        #[serde(default)]
        contrast: Option<f32>,
        #[serde(default)]
        invert: Option<bool>,
        #[serde(default)]
        threshold: Option<f32>,
        #[serde(default = "default_true")]
        resize_board: bool,
        #[serde(rename = "as", default)]
        as_ref: Option<String>,
    },
    /// Runs a structured drawing, banner, stamp, or transform op on an `AsciiArtboard`.
    AsciiEdit {
        key: String,
        op: String,
        #[serde(default)]
        x: Option<usize>,
        #[serde(default)]
        y: Option<usize>,
        #[serde(default)]
        x1: Option<usize>,
        #[serde(default)]
        y1: Option<usize>,
        #[serde(default)]
        width: Option<usize>,
        #[serde(default)]
        height: Option<usize>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        stamp: Option<String>,
        #[serde(default)]
        font: Option<AsciiBannerFont>,
        #[serde(default)]
        style: Option<AsciiBoxStyle>,
        #[serde(default)]
        ch: Option<String>,
        #[serde(default)]
        padding: Option<usize>,
        #[serde(default)]
        resize_to_fit: Option<bool>,
    },
    /// Manages non-destructive Object & Layer entries inside an `AsciiArtboard`.
    AsciiLayer {
        key: String,
        action: String,
        #[serde(default)]
        layer_id: Option<u32>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        layer_type: Option<String>,
        #[serde(default)]
        x: Option<i32>,
        #[serde(default)]
        y: Option<i32>,
        #[serde(default)]
        width: Option<usize>,
        #[serde(default)]
        height: Option<usize>,
        #[serde(default)]
        x1: Option<i32>,
        #[serde(default)]
        y1: Option<i32>,
        #[serde(default)]
        fill: Option<String>,
        #[serde(default)]
        stroke: Option<String>,
        #[serde(default)]
        border_radius: Option<u8>,
        #[serde(default)]
        shadow: Option<bool>,
        #[serde(default)]
        merge_junctions: Option<bool>,
        #[serde(default)]
        elbow: Option<bool>,
        #[serde(default)]
        arrow_start: Option<bool>,
        #[serde(default)]
        arrow_end: Option<bool>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        align: Option<AsciiTextAlign>,
        #[serde(default)]
        banner_font: Option<String>,
        #[serde(default)]
        stamp: Option<String>,
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        locked: Option<bool>,
        #[serde(default)]
        to_index: Option<usize>,
    },
}

/// Relational placement mode for [`Command::PlaceRelative`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelativePlacement {
    RightOf,
    LeftOf,
    Below,
    Above,
    InsideCenter,
    InsideTopLeft,
    InsideTopRight,
    InsideBottomLeft,
    InsideBottomRight,
}

/// Cross-axis alignment for [`Command::PlaceRelative`] and [`Command::StackLayout`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossAlign {
    #[default]
    Start,
    Center,
    End,
}

/// Primary flow direction for [`Command::StackLayout`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackDirection {
    Row,
    Column,
}

/// Host filesystem guard policy for headless CLI and MCP command execution.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FsPolicy {
    #[default]
    Unrestricted,
    Disabled,
    AllowDir(PathBuf),
}

impl FsPolicy {
    /// Checks whether reading `path` is permitted under this policy.
    pub fn check_read(&self, path: &Path) -> Result<PathBuf, String> {
        match self {
            Self::Unrestricted => Ok(path.to_path_buf()),
            Self::Disabled => Err("filesystem access disabled (`--no-fs`)".to_string()),
            Self::AllowDir(root) => {
                let canon_root = std::fs::canonicalize(root).map_err(|e| {
                    format!(
                        "allowed directory `{}` could not be resolved: {e}",
                        root.display()
                    )
                })?;
                let canon_path = std::fs::canonicalize(path)
                    .map_err(|e| format!("path `{}` could not be resolved: {e}", path.display()))?;
                if !canon_path.starts_with(&canon_root) {
                    return Err(format!(
                        "path `{}` escapes allowed directory `{}`",
                        path.display(),
                        root.display()
                    ));
                }
                Ok(canon_path)
            }
        }
    }

    /// Checks whether writing `path` (which may not exist yet) is permitted under this policy.
    pub fn check_write(&self, path: &Path) -> Result<PathBuf, String> {
        match self {
            Self::Unrestricted => Ok(path.to_path_buf()),
            Self::Disabled => Err("filesystem access disabled (`--no-fs`)".to_string()),
            Self::AllowDir(root) => {
                let canon_root = std::fs::canonicalize(root).map_err(|e| {
                    format!(
                        "allowed directory `{}` could not be resolved: {e}",
                        root.display()
                    )
                })?;
                let abs = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    std::env::current_dir()
                        .map_err(|e| format!("failed to read current directory: {e}"))?
                        .join(path)
                };
                if abs.exists() {
                    let canon_path = std::fs::canonicalize(&abs).map_err(|e| {
                        format!("path `{}` could not be resolved: {e}", path.display())
                    })?;
                    if !canon_path.starts_with(&canon_root) {
                        return Err(format!(
                            "path `{}` escapes allowed directory `{}`",
                            path.display(),
                            root.display()
                        ));
                    }
                    return Ok(canon_path);
                }

                let mut remainder = Vec::new();
                let mut cursor: &Path = abs.as_path();
                while !cursor.exists() {
                    let Some(name) = cursor.file_name() else {
                        break;
                    };
                    remainder.push(name.to_os_string());
                    let Some(parent) = cursor.parent() else {
                        return Err(format!(
                            "path `{}` has no existing ancestor",
                            path.display()
                        ));
                    };
                    cursor = parent;
                }
                let mut resolved = std::fs::canonicalize(cursor).map_err(|e| {
                    format!("ancestor `{}` could not be resolved: {e}", cursor.display())
                })?;
                for comp in remainder.into_iter().rev() {
                    for part in Path::new(&comp).components() {
                        match part {
                            Component::Normal(seg) => resolved.push(seg),
                            Component::CurDir => {}
                            Component::ParentDir => {
                                if !resolved.pop() {
                                    return Err(format!(
                                        "path `{}` escapes allowed directory `{}`",
                                        path.display(),
                                        root.display()
                                    ));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if !resolved.starts_with(&canon_root) {
                    return Err(format!(
                        "path `{}` escapes allowed directory `{}`",
                        path.display(),
                        root.display()
                    ));
                }
                Ok(resolved)
            }
        }
    }
}

fn default_one() -> f32 {
    1.0
}

fn default_unit_scale() -> [f32; 2] {
    [1.0, 1.0]
}

fn default_text_width() -> f32 {
    240.0
}

fn default_font_size() -> f32 {
    16.0
}

fn default_frame_width() -> f32 {
    Frame::DEFAULT_WIDTH
}

fn default_frame_height() -> f32 {
    Frame::DEFAULT_HEIGHT
}

fn default_line_stroke_width() -> f32 {
    2.0
}

fn default_flow_name() -> String {
    "Flow".to_string()
}

fn default_svg_extent() -> f32 {
    120.0
}

fn default_true() -> bool {
    true
}

/// Serializable result returned by [`Session::dispatch_command`] and [`Session::dispatch_batch`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CommandResult {
    ObjectCreated { key: String },
    ObjectsCreated { keys: Vec<String> },
    Affected { count: usize },
    Changed { changed: bool },
    Ok,
}

fn resolve_key(raw: &str, aliases: &HashMap<String, Vec<String>>) -> Result<String, String> {
    let Some(expr) = raw.strip_prefix('$') else {
        return Ok(raw.to_string());
    };
    if let Some((base, rest)) = expr.split_once('[') {
        let Some(idx_str) = rest.strip_suffix(']') else {
            return Err(format!("invalid alias reference `{raw}`"));
        };
        let idx: usize = idx_str
            .parse()
            .map_err(|_| format!("invalid alias index in `{raw}`"))?;
        let bound = aliases
            .get(base)
            .ok_or_else(|| format!("unknown batch alias `${base}`"))?;
        bound
            .get(idx)
            .cloned()
            .ok_or_else(|| format!("alias index `{idx}` out of bounds for `${base}`"))
    } else {
        let bound = aliases
            .get(expr)
            .ok_or_else(|| format!("unknown batch alias `${expr}`"))?;
        bound
            .first()
            .cloned()
            .ok_or_else(|| format!("batch alias `${expr}` bound zero objects"))
    }
}

fn bind_alias(
    aliases: &mut HashMap<String, Vec<String>>,
    as_ref: Option<String>,
    result: &CommandResult,
) {
    let Some(alias) = as_ref else {
        return;
    };
    let clean = alias.strip_prefix('$').unwrap_or(&alias).trim();
    if clean.is_empty() {
        return;
    }
    match result {
        CommandResult::ObjectCreated { key } => {
            aliases.insert(clean.to_string(), vec![key.clone()]);
        }
        CommandResult::ObjectsCreated { keys } => {
            aliases.insert(clean.to_string(), keys.clone());
        }
        _ => {}
    }
}

/// Converts batch `"as"` alias bindings into a JSON object mapping each alias to either
/// a single key string or an array of key strings (for multi-object commands).
pub fn batch_aliases_to_json(
    aliases: &BTreeMap<String, Vec<String>>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    for (alias, keys) in aliases {
        let value = if keys.len() == 1 {
            serde_json::Value::String(keys[0].clone())
        } else {
            serde_json::Value::Array(
                keys.iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            )
        };
        map.insert(alias.clone(), value);
    }
    map
}

fn resolve_parent(
    session: &Session,
    parent_key: Option<&str>,
    aliases: &HashMap<String, Vec<String>>,
) -> Result<Option<ObjectId>, String> {
    match parent_key {
        Some(pk) => {
            let resolved = resolve_key(pk, aliases)?;
            if let Some(id) = session.document().object_by_key(&resolved) {
                return Ok(Some(id));
            }
            if !pk.starts_with('$') {
                let matches = crate::schema::resolve_object_reference(session.document(), &resolved);
                match matches.as_slice() {
                    [id] => return Ok(Some(*id)),
                    [] => {}
                    _ => {
                        return Err(format!(
                            "ambiguous parent reference `{resolved}` matched {} objects; disambiguate with `<Parent>/<Name>` or `Name#<key>`",
                            matches.len()
                        ));
                    }
                }
            }
            Err(format!("missing parent key `{resolved}`"))
        }
        None => Ok(None),
    }
}

fn require_object(
    session: &Session,
    raw_key: &str,
    aliases: &HashMap<String, Vec<String>>,
) -> Result<ObjectId, String> {
    let key = resolve_key(raw_key, aliases)?;
    if key.trim().is_empty() {
        return Err(
            "empty object key (if passing $alias on Windows PowerShell, quote with single quotes or use a JSON file)"
                .to_string(),
        );
    }
    if let Some(id) = session.document().object_by_key(&key) {
        return Ok(id);
    }
    if !raw_key.starts_with('$') {
        let matches = crate::schema::resolve_object_reference(session.document(), &key);
        match matches.as_slice() {
            [id] => return Ok(*id),
            [] => {}
            _ => {
                return Err(format!(
                    "ambiguous object reference `{key}` matched {} objects; disambiguate with `<Parent>/<Name>` or `Name#<key>`",
                    matches.len()
                ));
            }
        }
    }
    Err(format!("missing object key `{key}`"))
}

fn require_objects(
    session: &Session,
    raw_keys: &[String],
    aliases: &HashMap<String, Vec<String>>,
) -> Result<Vec<ObjectId>, String> {
    let mut ids = Vec::with_capacity(raw_keys.len());
    for raw in raw_keys {
        ids.push(require_object(session, raw, aliases)?);
    }
    Ok(ids)
}

fn key_for_id(session: &Session, id: ObjectId) -> String {
    session
        .document()
        .object(id)
        .map(|o| o.key().to_string())
        .unwrap_or_default()
}

fn keys_for_ids(session: &Session, ids: &[ObjectId]) -> Vec<String> {
    ids.iter().map(|&id| key_for_id(session, id)).collect()
}

fn load_binary_input(
    file_path: Option<&str>,
    bytes_base64: Option<&str>,
    label: &str,
    fs_policy: &FsPolicy,
) -> Result<Vec<u8>, String> {
    match (file_path, bytes_base64) {
        (Some(_), Some(_)) => Err(format!(
            "specify either `file_path` or `bytes_base64` for {label}, not both"
        )),
        (Some(path), None) => {
            let safe_path = fs_policy.check_read(Path::new(path))?;
            let bytes = std::fs::read(&safe_path)
                .map_err(|e| format!("failed to read {label} `{path}`: {e}"))?;
            if bytes.is_empty() {
                return Err(format!("{label} file `{path}` is empty"));
            }
            Ok(bytes)
        }
        (None, Some(b64)) => {
            let bytes = decode_base64(b64)?;
            if bytes.is_empty() {
                return Err(format!("{label} `bytes_base64` decoded to empty bytes"));
            }
            Ok(bytes)
        }
        (None, None) => Err(format!("{label} requires `file_path` or `bytes_base64`")),
    }
}

fn resolve_image_dimensions(
    bytes: &[u8],
    width: Option<f32>,
    height: Option<f32>,
) -> Result<(f32, f32), String> {
    let validate = |v: f32, axis: &str| -> Result<f32, String> {
        if v.is_finite() && v > 0.0 {
            Ok(v)
        } else {
            Err(format!("image {axis} must be positive and finite"))
        }
    };
    match (width, height) {
        (Some(w), Some(h)) => Ok((validate(w, "width")?, validate(h, "height")?)),
        _ => {
            let (iw, ih) = crate::image_format::image_dimensions_from_bytes(bytes)
                .ok_or_else(|| "failed to decode image dimensions".to_string())?;
            if iw == 0 || ih == 0 {
                return Err("image has zero dimensions".to_string());
            }
            let aspect = iw as f32 / ih as f32;
            match (width, height) {
                (Some(w), None) => {
                    let w = validate(w, "width")?;
                    Ok((w, (w / aspect).max(1.0)))
                }
                (None, Some(h)) => {
                    let h = validate(h, "height")?;
                    Ok(((h * aspect).max(1.0), h))
                }
                (None, None) => Ok((iw as f32, ih as f32)),
                (Some(_), Some(_)) => unreachable!(),
            }
        }
    }
}

fn apply_path_style(
    path: &mut VectorPath,
    fill: Option<Paint>,
    stroke: Option<Paint>,
    stroke_width: f32,
    stroke_align: StrokeAlign,
) {
    if let Some(fill) = fill {
        path.fill = Some(fill.sanitized());
    }
    if let Some(stroke) = stroke {
        path.stroke = stroke.sanitized();
        path.stroke_width = if stroke_width.is_finite() && stroke_width > 0.0 {
            stroke_width
        } else {
            2.0
        };
    } else if stroke_width.is_finite() && stroke_width > 0.0 {
        path.stroke_width = stroke_width;
    }
    path.stroke_align = stroke_align;
}

fn insert_payload_object(
    session: &mut Session,
    name: String,
    payload: Payload,
    mut transform: Transform2D,
    parent: Option<ObjectId>,
) -> Result<ObjectId, String> {
    let mut post_patch: Option<Payload> = None;
    let new_obj = match payload {
        Payload::Path(mut v) => {
            let shift = v.shift_to_origin();
            if shift.x.abs() > 1e-4 || shift.y.abs() > 1e-4 {
                let delta = transform.map_vector(shift);
                transform.translation = Vec2::new(
                    transform.translation.x + delta.x,
                    transform.translation.y + delta.y,
                );
            }
            NewObject::Path(v)
        }
        Payload::Image(img) => {
            let bytes = session
                .document()
                .asset_bytes(img.asset)
                .ok_or_else(|| format!("missing image asset `{}`", img.asset))?
                .to_vec();
            let preserve = Payload::Image(img.clone());
            if img.pip_state.is_some() || img.url.is_some() || (img.opacity - 1.0).abs() > 1e-6 {
                post_patch = Some(preserve);
            }
            NewObject::Image {
                width: img.width,
                height: img.height,
                bytes,
            }
        }
        Payload::AnimatedImage(anim) => {
            let bytes = session
                .document()
                .asset_bytes(anim.asset)
                .ok_or_else(|| format!("missing animated_image asset `{}`", anim.asset))?
                .to_vec();
            let preserve = Payload::AnimatedImage(anim.clone());
            if anim.url.is_some()
                || (anim.opacity - 1.0).abs() > 1e-6
                || !anim.playing
                || anim.current_frame != 0
            {
                post_patch = Some(preserve);
            }
            NewObject::AnimatedImage {
                width: anim.width,
                height: anim.height,
                bytes,
            }
        }
        Payload::Svg(svg) => {
            let bytes = session
                .document()
                .asset_bytes(svg.asset)
                .ok_or_else(|| format!("missing svg asset `{}`", svg.asset))?
                .to_vec();
            if svg.url.is_some() {
                post_patch = Some(Payload::Svg(svg.clone()));
            }
            NewObject::Svg {
                width: svg.width,
                height: svg.height,
                color: svg.color,
                preserve_colors: svg.preserve_colors,
                bytes,
            }
        }
        Payload::Text(v) => NewObject::Text(v),
        Payload::CodeBlock(v) => NewObject::CodeBlock(v),
        Payload::Markdown(v) => NewObject::Markdown(v),
        Payload::Bookmark(v) => NewObject::Bookmark(v),
        Payload::ColorPalette(v) => NewObject::ColorPalette(v),
        Payload::TodoList(v) => NewObject::TodoList(v),
        Payload::ScheduledTasks(v) => NewObject::ScheduledTasks(v),
        Payload::CopyFiles(v) => NewObject::CopyFiles(v),
        Payload::AsciiArtboard(v) => NewObject::AsciiArtboard(v),
        Payload::ComicGrid(v) => NewObject::ComicGrid(v),
        Payload::Frame(v) => NewObject::Frame(v),
        Payload::Group(v) => NewObject::Group(v),
        Payload::Draw(v) => NewObject::Draw(v),
        Payload::Line(v) => NewObject::Line(v),
        Payload::Node(v) => NewObject::Node(v),
        Payload::Flow(v) => NewObject::Flow(v),
        Payload::PluginObject(v) => NewObject::PluginObject(v),
        Payload::Placeholder(_) => {
            return Err("placeholder objects cannot be created from commands".into());
        }
    };
    let id = match session.exec(AddObject {
        name,
        object: new_obj,
        transform,
        parent,
    }) {
        OpResult::Done(id) => id,
        OpResult::Rejected(r) => return Err(format!("add_object rejected: {r:?}")),
    };
    if let Some(target_payload) = post_patch {
        let _ = session.exec(ApplyPayloads {
            updates: vec![(id, target_payload)],
            transforms: Vec::new(),
            coalesce: false,
        });
    }
    Ok(id)
}

fn resolve_connection_id(
    session: &Session,
    to_object: ObjectId,
    to_socket: SocketKey,
    from_key: Option<&str>,
    from_socket: Option<&str>,
    aliases: &HashMap<String, Vec<String>>,
) -> Result<Option<ConnectionId>, String> {
    if from_key.is_none() && from_socket.is_none() {
        return Ok(session
            .document()
            .connection_to_input(to_object, to_socket)
            .map(|(cid, _)| cid));
    }
    let from_obj = match from_key {
        Some(fk) => Some(require_object(session, fk, aliases)?),
        None => None,
    };
    let from_sock = match from_socket {
        Some(fs) => Some(SocketKey::intern(fs).ok_or_else(|| format!("invalid socket `{fs}`"))?),
        None => None,
    };
    let found = session
        .document()
        .connections_to(to_object)
        .into_iter()
        .find(|(_, conn)| {
            conn.to_socket == to_socket
                && from_obj.is_none_or(|id| conn.from_object == id)
                && from_sock.is_none_or(|sk| conn.from_socket == sk)
        })
        .map(|(cid, _)| cid);
    Ok(found)
}

impl Session {
    /// Executes one serializable [`Command`] against this session.
    pub fn dispatch_command(&mut self, command: Command) -> Result<CommandResult, String> {
        self.dispatch_command_with_policy(command, &FsPolicy::Unrestricted)
    }

    /// Executes one serializable [`Command`] under an explicit [`FsPolicy`].
    pub fn dispatch_command_with_policy(
        &mut self,
        command: Command,
        fs_policy: &FsPolicy,
    ) -> Result<CommandResult, String> {
        let mut aliases = HashMap::new();
        self.dispatch_command_with_aliases(command, &mut aliases, fs_policy)
    }

    /// Executes a batch of [`Command`]s in sequence, allowing `"as"` / `"$alias"` bindings.
    pub fn dispatch_batch(&mut self, commands: Vec<Command>) -> Result<Vec<CommandResult>, String> {
        self.dispatch_batch_with_policy(commands, &FsPolicy::Unrestricted)
    }

    /// Executes a batch of [`Command`]s under an explicit [`FsPolicy`].
    pub fn dispatch_batch_with_policy(
        &mut self,
        commands: Vec<Command>,
        fs_policy: &FsPolicy,
    ) -> Result<Vec<CommandResult>, String> {
        self.dispatch_batch_with_policy_and_aliases(commands, fs_policy)
            .map(|(results, _)| results)
    }

    /// Executes a batch of [`Command`]s under an explicit [`FsPolicy`], returning both results
    /// and the sorted map of `"as"` alias bindings created during execution.
    pub fn dispatch_batch_with_policy_and_aliases(
        &mut self,
        commands: Vec<Command>,
        fs_policy: &FsPolicy,
    ) -> Result<(Vec<CommandResult>, BTreeMap<String, Vec<String>>), String> {
        let mut aliases = HashMap::new();
        let mut results = Vec::with_capacity(commands.len());
        for (idx, cmd) in commands.into_iter().enumerate() {
            let cmd_label = serde_json::to_value(&cmd)
                .ok()
                .and_then(|v| v.get("cmd").and_then(|c| c.as_str()).map(str::to_string))
                .unwrap_or_else(|| "unknown".to_string());
            let res = self
                .dispatch_command_with_aliases(cmd, &mut aliases, fs_policy)
                .map_err(|err| format!("command[{idx}] ({cmd_label}): {err}"))?;
            results.push(res);
        }
        let sorted = aliases.into_iter().collect();
        Ok((results, sorted))
    }

    /// Executes a batch inside a single undo transaction; rolls back cleanly on any error.
    pub fn dispatch_batch_atomic(
        &mut self,
        commands: Vec<Command>,
        label: Option<String>,
    ) -> Result<Vec<CommandResult>, String> {
        self.dispatch_batch_atomic_with_policy(commands, label, &FsPolicy::Unrestricted)
    }

    /// Executes an atomic batch under an explicit [`FsPolicy`].
    pub fn dispatch_batch_atomic_with_policy(
        &mut self,
        commands: Vec<Command>,
        label: Option<String>,
        fs_policy: &FsPolicy,
    ) -> Result<Vec<CommandResult>, String> {
        self.dispatch_batch_atomic_with_policy_and_aliases(commands, label, fs_policy)
            .map(|(results, _)| results)
    }

    /// Executes an atomic batch under an explicit [`FsPolicy`], returning both results
    /// and the sorted map of `"as"` alias bindings created during execution.
    pub fn dispatch_batch_atomic_with_policy_and_aliases(
        &mut self,
        commands: Vec<Command>,
        label: Option<String>,
        fs_policy: &FsPolicy,
    ) -> Result<(Vec<CommandResult>, BTreeMap<String, Vec<String>>), String> {
        let started_tx = self.begin_transaction(label);
        match self.dispatch_batch_with_policy_and_aliases(commands, fs_policy) {
            Ok(out) => {
                if started_tx {
                    let _ = self.commit_transaction();
                }
                Ok(out)
            }
            Err(err) => {
                if started_tx {
                    let _ = self.abort_transaction();
                }
                Err(err)
            }
        }
    }

    fn dispatch_command_with_aliases(
        &mut self,
        command: Command,
        aliases: &mut HashMap<String, Vec<String>>,
        fs_policy: &FsPolicy,
    ) -> Result<CommandResult, String> {
        match command {
            Command::AddObject {
                name,
                kind,
                data,
                x,
                y,
                rotation,
                scale_x,
                scale_y,
                parent_key,
                as_ref,
            } => {
                if !x.is_finite()
                    || !y.is_finite()
                    || !rotation.is_finite()
                    || !scale_x.is_finite()
                    || !scale_y.is_finite()
                {
                    return Err("object transform values must be finite".to_string());
                }
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let payload = payload_from_kind_and_json(&kind, data, self.document())?;
                let transform = Transform2D {
                    translation: Vec2::new(x, y),
                    rotation,
                    scale: Vec2::new(scale_x, scale_y),
                };
                let id = insert_payload_object(self, name, payload, transform, parent)?;
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddPath {
                name,
                d,
                x,
                y,
                fill_rule,
                corner_radius,
                fill,
                stroke,
                stroke_width,
                stroke_align,
                parent_key,
                as_ref,
            } => {
                if !x.is_finite() || !y.is_finite() {
                    return Err("path x and y must be finite".to_string());
                }
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let geom = duckx_geom::PathData::from_svg_d(&d, fill_rule)?;
                let mut path = VectorPath::from_geometry(geom);
                let shift = path.shift_to_origin();
                path.corner_radius = if corner_radius.is_finite() {
                    corner_radius.max(0.0)
                } else {
                    0.0
                };
                apply_path_style(&mut path, fill, stroke, stroke_width, stroke_align);
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Path(path),
                    transform: Transform2D {
                        translation: Vec2::new(x + shift.x, y + shift.y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_path rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddRect {
                name,
                x,
                y,
                width,
                height,
                corner_radius,
                fill,
                stroke,
                stroke_width,
                stroke_align,
                parent_key,
                as_ref,
            } => {
                if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                    return Err("rectangle width and height must be positive".to_string());
                }
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let mut path = VectorPath::rectangle(width, height, corner_radius);
                apply_path_style(&mut path, fill, stroke, stroke_width, stroke_align);
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Path(path),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_rect rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddEllipse {
                name,
                x,
                y,
                width,
                height,
                fill,
                stroke,
                stroke_width,
                stroke_align,
                parent_key,
                as_ref,
            } => {
                if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                    return Err("ellipse width and height must be positive".to_string());
                }
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let mut path = VectorPath::ellipse(width, height);
                apply_path_style(&mut path, fill, stroke, stroke_width, stroke_align);
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Path(path),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_ellipse rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddPolygon {
                name,
                sides,
                x,
                y,
                width,
                height,
                fill,
                stroke,
                stroke_width,
                stroke_align,
                parent_key,
                as_ref,
            } => {
                if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                    return Err("polygon width and height must be positive".to_string());
                }
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let mut path = VectorPath::polygon(sides, width, height);
                apply_path_style(&mut path, fill, stroke, stroke_width, stroke_align);
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Path(path),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_polygon rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddLine {
                name,
                from,
                to,
                stroke,
                stroke_width,
                arrow_start,
                arrow_end,
                stroke_dashed,
                parent_key,
                as_ref,
            } => {
                if !from[0].is_finite()
                    || !from[1].is_finite()
                    || !to[0].is_finite()
                    || !to[1].is_finite()
                {
                    return Err("line endpoints must be finite".to_string());
                }
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let (mut line, translation) = Line::from_endpoints(
                    Vec2::new(from[0], from[1]),
                    Vec2::new(to[0], to[1]),
                    stroke.unwrap_or(Rgba::BLACK),
                    stroke_width,
                );
                line.arrow_start = arrow_start;
                line.arrow_end = arrow_end;
                line.stroke_dashed = stroke_dashed;
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Line(line),
                    transform: Transform2D {
                        translation,
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_line rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddFlow {
                name,
                from,
                to,
                direction,
                label,
                style,
                as_ref,
            } => {
                let start = resolve_flow_end(self, &from, Vec2::ZERO, aliases)?;
                let end = resolve_flow_end(self, &to, Vec2::ZERO, aliases)?;
                let mut flow = Flow::new(start, end);
                if let Some(style) = style {
                    crate::io_flow::apply_style_json(&mut flow, style)?;
                }
                if let Some(direction) = direction {
                    flow.set_direction(direction);
                }
                if label.is_some() {
                    flow.set_label(label.as_deref());
                }
                let id = match self.exec(AddFlow { name, flow }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_flow rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::SetFlowEnd { key, end, spec } => {
                let id = require_object(self, &key, aliases)?;
                if !matches!(
                    self.document().object_payload_ref(id),
                    Some(Payload::Flow(_))
                ) {
                    return Err(format!("object `{key}` is not a flow"));
                }
                let side = FlowSide::parse(&end)
                    .ok_or_else(|| format!("flow end must be `start` or `end`, got `{end}`"))?;
                let origin = self.document().flow_origin(id);
                let end = resolve_flow_end(self, &spec, origin, aliases)?;
                match self.exec(SetFlowEnd { id, side, end }) {
                    OpResult::Done(()) => Ok(CommandResult::Changed { changed: true }),
                    OpResult::Rejected(r) => Err(format!("set_flow_end rejected: {r:?}")),
                }
            }
            Command::AddText {
                name,
                text,
                x,
                y,
                width,
                font_size,
                color,
                fill,
                align,
                parent_key,
                as_ref,
            } => {
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let mut payload = Text::new(text);
                payload.width = width.max(24.0);
                payload.font_size = font_size.clamp(6.0, 512.0);
                if let Some(color) = color {
                    payload.color = color;
                }
                if let Some(fill) = fill {
                    payload.fill = fill;
                }
                if let Some(align) = align {
                    payload.align = align;
                }
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Text(payload),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_text rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddFrame {
                name,
                x,
                y,
                width,
                height,
                fill,
                stroke,
                stroke_width,
                corner_radius,
                as_ref,
            } => {
                let mut frame = Frame::new(width, height);
                if let Some(fill) = fill {
                    frame.fill = fill;
                }
                if let Some(stroke) = stroke {
                    frame.stroke = stroke;
                }
                if let Some(sw) = stroke_width
                    && sw.is_finite()
                {
                    frame.stroke_width = sw.clamp(0.0, 255.0);
                }
                if let Some(cr) = corner_radius
                    && cr.is_finite()
                {
                    frame.corner_radius = cr.clamp(0.0, 512.0);
                }
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Frame(frame),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent: None,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_frame rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddNode {
                name,
                kind,
                params,
                output,
                collapsed,
                x,
                y,
                parent_key,
                as_ref,
            } => {
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let mut spec = serde_json::Map::new();
                spec.insert("kind".to_string(), serde_json::Value::String(kind));
                spec.insert("collapsed".to_string(), serde_json::Value::Bool(collapsed));
                if !params.is_null() {
                    spec.insert("params".to_string(), params);
                }
                if let Some(out) = output {
                    spec.insert("output".to_string(), out);
                }
                let mut node = node_from_json(serde_json::Value::Object(spec))?;
                if let NodeParams::Lut3d(ref lut) = node.params {
                    let trimmed = lut.path.trim();
                    if !trimmed.is_empty() {
                        let _ = fs_policy.check_read(std::path::Path::new(trimmed))?;
                    }
                }
                if let NodeParams::Prompt {
                    ref mut attachments, ..
                } = node.params
                {
                    for att in attachments.iter_mut() {
                        match att {
                            crate::PromptAttachment::CanvasObject { key } => {
                                *key = resolve_key(key, aliases)?;
                            }
                            crate::PromptAttachment::File { path } => {
                                let trimmed = path.trim();
                                if !trimmed.is_empty() {
                                    let _ = fs_policy.check_read(std::path::Path::new(trimmed))?;
                                }
                            }
                        }
                    }
                    node.params.sanitize();
                }
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Node(node),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_node rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddCustomNode {
                name,
                custom,
                x,
                y,
                parent_key,
                as_ref,
            } => {
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Node(NodePayload::from_params(
                        NodeParams::Custom(custom),
                        false,
                    )),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => {
                        return Err(format!("add_custom_node rejected: {r:?}"));
                    }
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddImage {
                name,
                file_path,
                bytes_base64,
                width,
                height,
                x,
                y,
                parent_key,
                as_ref,
            } => {
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let bytes = load_binary_input(
                    file_path.as_deref(),
                    bytes_base64.as_deref(),
                    "image",
                    fs_policy,
                )?;
                let (width, height) = resolve_image_dimensions(&bytes, width, height)?;
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Image {
                        width,
                        height,
                        bytes,
                    },
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_image rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddAnimatedImage {
                name,
                file_path,
                bytes_base64,
                width,
                height,
                x,
                y,
                playing,
                current_frame,
                parent_key,
                as_ref,
            } => {
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let bytes = load_binary_input(
                    file_path.as_deref(),
                    bytes_base64.as_deref(),
                    "animated_image",
                    fs_policy,
                )?;
                let (width, height) = resolve_image_dimensions(&bytes, width, height)?;
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::AnimatedImage {
                        width,
                        height,
                        bytes,
                    },
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => {
                        return Err(format!("add_animated_image rejected: {r:?}"));
                    }
                };
                if !playing || current_frame != 0 {
                    let _ = self.set_animated_image_playback(id, playing, current_frame);
                }
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::AddSvg {
                name,
                file_path,
                svg,
                bytes_base64,
                width,
                height,
                color,
                preserve_colors,
                x,
                y,
                parent_key,
                as_ref,
            } => {
                if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                    return Err("svg width and height must be positive".to_string());
                }
                let parent = resolve_parent(self, parent_key.as_deref(), aliases)?;
                let bytes = match (svg, file_path, bytes_base64) {
                    (Some(text), None, None) => {
                        if text.trim().is_empty() {
                            return Err("svg text cannot be empty".to_string());
                        }
                        text.into_bytes()
                    }
                    (None, fp, b64) => {
                        load_binary_input(fp.as_deref(), b64.as_deref(), "svg", fs_policy)?
                    }
                    _ => {
                        return Err(
                            "add_svg requires exactly one of `svg`, `file_path`, or `bytes_base64`"
                                .to_string(),
                        );
                    }
                };
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Svg {
                        width,
                        height,
                        color: color.unwrap_or(Rgba::BLACK),
                        preserve_colors,
                        bytes,
                    },
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_svg rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::PatchObject { key, patch } => {
                let id = require_object(self, &key, aliases)?;
                let Some(before) = self.document().object_payload(id) else {
                    return Err(format!("missing payload for `{key}`"));
                };
                let mut after = patch_existing_payload(&before, patch, self.document())?;
                if let Payload::Node(ref mut node) = after {
                    if let NodeParams::Lut3d(ref lut) = node.params {
                        let trimmed = lut.path.trim();
                        if !trimmed.is_empty() {
                            let _ = fs_policy.check_read(std::path::Path::new(trimmed))?;
                        }
                    }
                    if let NodeParams::Prompt {
                        ref mut attachments, ..
                    } = node.params
                    {
                        for att in attachments.iter_mut() {
                            match att {
                                crate::PromptAttachment::CanvasObject { key } => {
                                    *key = resolve_key(key, aliases)?;
                                }
                                crate::PromptAttachment::File { path } => {
                                    let trimmed = path.trim();
                                    if !trimmed.is_empty() {
                                        let _ =
                                            fs_policy.check_read(std::path::Path::new(trimmed))?;
                                    }
                                }
                            }
                        }
                        node.params.sanitize();
                    }
                }
                if after == before {
                    return Ok(CommandResult::Changed { changed: false });
                }
                match after {
                    Payload::Node(node) => match self.exec(SetNode {
                        id,
                        node,
                        coalesce: false,
                    }) {
                        OpResult::Done(()) => Ok(CommandResult::Changed { changed: true }),
                        OpResult::Rejected(r) => Err(format!("patch_object rejected: {r:?}")),
                    },
                    other => match self.exec(ApplyPayloads {
                        updates: vec![(id, other)],
                        transforms: Vec::new(),
                        coalesce: false,
                    }) {
                        OpResult::Done(n) => Ok(CommandResult::Changed { changed: n > 0 }),
                        OpResult::Rejected(r) => Err(format!("patch_object rejected: {r:?}")),
                    },
                }
            }
            Command::SetTransform {
                key,
                x,
                y,
                rotation,
                scale_x,
                scale_y,
            } => {
                let id = require_object(self, &key, aliases)?;
                let Some(before) = self.document().object(id).map(|o| o.transform()) else {
                    return Err(format!("missing object key `{key}`"));
                };
                let mut after = before;
                if let Some(vx) = x {
                    if !vx.is_finite() {
                        return Err("x must be finite".to_string());
                    }
                    after.translation.x = vx;
                }
                if let Some(vy) = y {
                    if !vy.is_finite() {
                        return Err("y must be finite".to_string());
                    }
                    after.translation.y = vy;
                }
                if let Some(rot) = rotation {
                    if !rot.is_finite() {
                        return Err("rotation must be finite".to_string());
                    }
                    after.rotation = rot;
                }
                if let Some(sx) = scale_x {
                    if !sx.is_finite() || sx == 0.0 {
                        return Err("scale_x must be finite and non-zero".to_string());
                    }
                    after.scale.x = sx;
                }
                if let Some(sy) = scale_y {
                    if !sy.is_finite() || sy == 0.0 {
                        return Err("scale_y must be finite and non-zero".to_string());
                    }
                    after.scale.y = sy;
                }
                if after == before {
                    return Ok(CommandResult::Changed { changed: false });
                }
                match self.exec(ApplyTransforms {
                    updates: vec![(id, after)],
                    coalesce: false,
                }) {
                    OpResult::Done(n) => Ok(CommandResult::Changed { changed: n > 0 }),
                    OpResult::Rejected(r) => Err(format!("set_transform rejected: {r:?}")),
                }
            }
            Command::SetSize { key, width, height } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(SetObjectSize {
                    id,
                    width,
                    height,
                    coalesce: false,
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("set_size rejected: {r:?}")),
                }
            }
            Command::SetUrl { key, url } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(SetObjectUrl { id, url }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("set_url rejected: {r:?}")),
                }
            }
            Command::SetParents { changes } => {
                let mut resolved = Vec::with_capacity(changes.len());
                for change in changes {
                    let id = require_object(self, &change.key, aliases)?;
                    let parent = resolve_parent(self, change.parent_key.as_deref(), aliases)?;
                    resolved.push((id, parent));
                }
                match self.exec(SetParents { changes: resolved }) {
                    OpResult::Done(count) => Ok(CommandResult::Affected { count }),
                    OpResult::Rejected(r) => Err(format!("set_parents rejected: {r:?}")),
                }
            }
            Command::ReplaceImage {
                key,
                file_path,
                bytes_base64,
                width,
                height,
            } => {
                let id = require_object(self, &key, aliases)?;
                let bytes = load_binary_input(
                    file_path.as_deref(),
                    bytes_base64.as_deref(),
                    "image",
                    fs_policy,
                )?;
                let size = if width.is_some() || height.is_some() {
                    Some(resolve_image_dimensions(&bytes, width, height)?)
                } else {
                    None
                };
                match self.exec(ReplaceImageBytes {
                    items: vec![ReplaceImageItem {
                        id,
                        bytes,
                        size,
                        transform: None,
                    }],
                }) {
                    OpResult::Done(count) => Ok(CommandResult::Affected { count }),
                    OpResult::Rejected(r) => Err(format!("replace_image rejected: {r:?}")),
                }
            }
            Command::DeleteByKeys { keys } => {
                let ids = require_objects(self, &keys, aliases)?;
                let count = match self.exec(DeleteObjectIds { ids }) {
                    OpResult::Done(count) => count,
                    OpResult::Rejected(r) => return Err(format!("delete rejected: {r:?}")),
                };
                Ok(CommandResult::Affected { count })
            }
            Command::CopyByKeys { keys, out_path } => {
                let ids = require_objects(self, &keys, aliases)?;
                let expanded = expand_clipboard_ids(&self.document, &ids);
                let bundle = ClipboardBundle::capture(&self.document, &expanded)
                    .ok_or_else(|| "nothing to copy".to_string())?;
                if let Some(path) = out_path.as_deref() {
                    let checked = fs_policy.check_write(Path::new(path))?;
                    bundle
                        .write_package_atomic(&checked)
                        .map_err(|e| format!("write clipboard bundle: {e}"))?;
                }
                let count = bundle.objects.len();
                self.clipboard = Some(bundle);
                Ok(CommandResult::Affected { count })
            }
            Command::CutByKeys { keys, out_path } => {
                let ids = require_objects(self, &keys, aliases)?;
                let expanded = expand_clipboard_ids(&self.document, &ids);
                let bundle = ClipboardBundle::capture(&self.document, &expanded)
                    .ok_or_else(|| "nothing to cut".to_string())?;
                if let Some(path) = out_path.as_deref() {
                    let checked = fs_policy.check_write(Path::new(path))?;
                    bundle
                        .write_package_atomic(&checked)
                        .map_err(|e| format!("write clipboard bundle: {e}"))?;
                }
                self.clipboard = Some(bundle);
                let count = match self.exec(DeleteObjectIds { ids: expanded }) {
                    OpResult::Done(count) => count,
                    OpResult::Rejected(r) => return Err(format!("cut delete rejected: {r:?}")),
                };
                Ok(CommandResult::Affected { count })
            }
            Command::Paste {
                x,
                y,
                offset_x,
                offset_y,
                in_place,
                from_path,
                bundle_base64,
                as_ref,
            } => {
                let bundle = if let Some(b64) = bundle_base64.as_deref() {
                    let bytes = decode_base64(b64)?;
                    decode_clipboard_bytes(&bytes)?
                } else if let Some(path) = from_path.as_deref() {
                    let checked = fs_policy.check_read(Path::new(path))?;
                    let bytes = std::fs::read(&checked)
                        .map_err(|e| format!("read clipboard bundle `{}`: {e}", checked.display()))?;
                    decode_clipboard_bytes(&bytes)?
                } else {
                    self.clipboard
                        .clone()
                        .ok_or_else(|| "clipboard is empty".to_string())?
                };
                let orig_center = Vec2::new(
                    bundle.bounds_min.x + bundle.bounds_size.x * 0.5,
                    bundle.bounds_min.y + bundle.bounds_size.y * 0.5,
                );
                let default_offset = if in_place { 0.0 } else { 24.0 };
                let anchor_center = Vec2::new(
                    x.unwrap_or_else(|| orig_center.x + offset_x.unwrap_or(default_offset)),
                    y.unwrap_or_else(|| orig_center.y + offset_y.unwrap_or(default_offset)),
                );
                let pasted = match self.exec(PasteObjects {
                    bundle,
                    anchor_center,
                }) {
                    OpResult::Done(ids) => ids,
                    OpResult::Rejected(r) => return Err(format!("paste rejected: {r:?}")),
                };
                let res = CommandResult::ObjectsCreated {
                    keys: keys_for_ids(self, &pasted),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::DuplicateByKeys {
                keys,
                offset_x,
                offset_y,
                as_ref,
            } => {
                let ids = require_objects(self, &keys, aliases)?;
                let op = match (offset_x, offset_y) {
                    (None, None) => DuplicateObjectIds::with_default_offset(ids),
                    (ox, oy) => DuplicateObjectIds {
                        ids,
                        offset: Vec2::new(ox.unwrap_or(0.0), oy.unwrap_or(0.0)),
                    },
                };
                let clones = match self.exec(op) {
                    OpResult::Done(clones) => clones,
                    OpResult::Rejected(r) => return Err(format!("duplicate rejected: {r:?}")),
                };
                let res = CommandResult::ObjectsCreated {
                    keys: keys_for_ids(self, &clones),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::DuplicateNodesWithWires {
                keys,
                offset_x,
                offset_y,
                as_ref,
            } => {
                let ids = require_objects(self, &keys, aliases)?;
                let offset = match (offset_x, offset_y) {
                    (None, None) => Vec2::new(24.0, 24.0),
                    (ox, oy) => Vec2::new(ox.unwrap_or(0.0), oy.unwrap_or(0.0)),
                };
                let clones = match self.exec(DuplicateNodesWithWires {
                    sources: ids,
                    offset,
                }) {
                    OpResult::Done(clones) => clones,
                    OpResult::Rejected(r) => {
                        return Err(format!("duplicate_nodes_with_wires rejected: {r:?}"));
                    }
                };
                let res = CommandResult::ObjectsCreated {
                    keys: keys_for_ids(self, &clones),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::GroupByKeys { keys, name, as_ref } => {
                let ids = require_objects(self, &keys, aliases)?;
                let custom_name = name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let group_res = match custom_name {
                    Some(name) => self.exec(GroupObjectsNamed { ids, name }),
                    None => self.exec(GroupObjects { ids }),
                };
                let group_id = match group_res {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("group rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, group_id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::UngroupByKey { key, as_ref } => {
                let id = require_object(self, &key, aliases)?;
                let members = match self.exec(UngroupObjects { id }) {
                    OpResult::Done(members) => members,
                    OpResult::Rejected(r) => return Err(format!("ungroup rejected: {r:?}")),
                };
                let res = CommandResult::ObjectsCreated {
                    keys: keys_for_ids(self, &members),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::MakeClippingMask { keys, name, as_ref } => {
                let ids = require_objects(self, &keys, aliases)?;
                let custom_name = name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let mask_res = match custom_name {
                    Some(name) => self.exec(MakeClippingMaskNamed { ids, name }),
                    None => self.exec(MakeClippingMask { ids }),
                };
                let group_id = match mask_res {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => {
                        return Err(format!("make_clipping_mask rejected: {r:?}"));
                    }
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, group_id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::ReleaseClippingMask { key } => {
                let id = require_object(self, &key, aliases)?;
                let group_id = match self.exec(ReleaseClippingMask { id }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => {
                        return Err(format!("release_clipping_mask rejected: {r:?}"));
                    }
                };
                Ok(CommandResult::ObjectCreated {
                    key: key_for_id(self, group_id),
                })
            }
            Command::ReorderByKeys { keys, movement } => {
                let ids = require_objects(self, &keys, aliases)?;
                match self.exec(ReorderObjectIds {
                    ids,
                    movement: movement.into(),
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("reorder rejected: {r:?}")),
                }
            }
            Command::AlignByKeys {
                keys,
                kind,
                target,
                key_object,
            } => {
                let ids = require_objects(self, &keys, aliases)?;
                let resolved_target = match target {
                    AlignTargetParam::Auto => AlignTarget::Auto,
                    AlignTargetParam::Selection => AlignTarget::Selection,
                    AlignTargetParam::ParentFrame => AlignTarget::ParentFrame,
                    AlignTargetParam::KeyObject => {
                        let ko_raw = key_object.as_deref().ok_or_else(|| {
                            "align target `key_object` requires `key_object` field".to_string()
                        })?;
                        AlignTarget::KeyObject(require_object(self, ko_raw, aliases)?)
                    }
                };
                match self.exec(AlignObjectIds {
                    ids,
                    kind: kind.into(),
                    target: resolved_target,
                }) {
                    OpResult::Done(count) => Ok(CommandResult::Affected { count }),
                    OpResult::Rejected(r) => Err(format!("align rejected: {r:?}")),
                }
            }
            Command::DistributeByKeys { keys, kind } => {
                let ids = require_objects(self, &keys, aliases)?;
                match self.exec(DistributeObjectIds {
                    ids,
                    kind: kind.into(),
                }) {
                    OpResult::Done(count) => Ok(CommandResult::Affected { count }),
                    OpResult::Rejected(r) => Err(format!("distribute rejected: {r:?}")),
                }
            }
            Command::NudgeByKeys { keys, dx, dy } => {
                let ids = require_objects(self, &keys, aliases)?;
                match self.exec(NudgeObjectIds {
                    ids,
                    delta: Vec2::new(dx, dy),
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("nudge rejected: {r:?}")),
                }
            }
            Command::Pathfinder { op, keys, as_ref } => {
                let ids = require_objects(self, &keys, aliases)?;
                let created = match self.exec(PathfinderApply { op: op.into(), ids }) {
                    OpResult::Done(created) => created,
                    OpResult::Rejected(r) => return Err(format!("pathfinder rejected: {r:?}")),
                };
                let res = CommandResult::ObjectsCreated {
                    keys: keys_for_ids(self, &created),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::MakeCompoundPath {
                keys,
                fill_rule,
                as_ref,
            } => {
                let ids = require_objects(self, &keys, aliases)?;
                let id = match self.exec(MakeCompoundPath { ids, fill_rule }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => {
                        return Err(format!("make_compound_path rejected: {r:?}"));
                    }
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::ReleaseCompoundPath { key, as_ref } => {
                let id = require_object(self, &key, aliases)?;
                let created = match self.exec(ReleaseCompoundPath { id }) {
                    OpResult::Done(created) => created,
                    OpResult::Rejected(r) => {
                        return Err(format!("release_compound_path rejected: {r:?}"));
                    }
                };
                let res = CommandResult::ObjectsCreated {
                    keys: keys_for_ids(self, &created),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::OutlineStroke { keys } => {
                let ids = require_objects(self, &keys, aliases)?;
                match self.exec(OutlineStroke { ids }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("outline_stroke rejected: {r:?}")),
                }
            }
            Command::SetPathFillRule { key, fill_rule } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(SetPathFillRule { id, fill_rule }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("set_path_fill_rule rejected: {r:?}")),
                }
            }
            Command::MergePathPoints { key, points } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(MergePathPoints { id, points }) {
                    OpResult::Done(merged) => Ok(CommandResult::Affected {
                        count: merged.len(),
                    }),
                    OpResult::Rejected(r) => Err(format!("merge_path_points rejected: {r:?}")),
                }
            }
            Command::AlignPathPoints {
                key,
                points,
                kind,
                key_point,
            } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(AlignPathPoints {
                    id,
                    points,
                    kind: kind.into(),
                    key_point,
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("align_path_points rejected: {r:?}")),
                }
            }
            Command::DistributePathPoints { key, points, kind } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(DistributePathPoints {
                    id,
                    points,
                    kind: kind.into(),
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("distribute_path_points rejected: {r:?}")),
                }
            }
            Command::TransformPathPoints {
                key,
                points,
                pivot,
                scale,
                rotation,
                translation,
            } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(TransformPathPoints {
                    id,
                    points,
                    pivot_world: pivot.map(|[x, y]| Vec2::new(x, y)),
                    scale: Vec2::new(scale[0], scale[1]),
                    rotation,
                    translation: Vec2::new(translation[0], translation[1]),
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("transform_path_points rejected: {r:?}")),
                }
            }
            Command::DeletePathPoints { key, points } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(DeletePathPoints { id, points }) {
                    OpResult::Done(_) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("delete_path_points rejected: {r:?}")),
                }
            }
            Command::PastePathSubpaths { key, subpaths } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(PastePathSubpaths {
                    id,
                    subpaths_world: subpaths,
                }) {
                    OpResult::Done(created) => Ok(CommandResult::Affected {
                        count: created.len(),
                    }),
                    OpResult::Rejected(r) => Err(format!("paste_path_subpaths rejected: {r:?}")),
                }
            }
            Command::MoveByKey { key, x, y } => {
                let id = require_object(self, &key, aliases)?;
                let Some(mut transform) = self.document().object(id).map(|o| o.transform()) else {
                    return Err(format!("missing object key `{key}`"));
                };
                transform.translation = Vec2::new(x, y);
                let count = match self.exec(ApplyTransforms {
                    updates: vec![(id, transform)],
                    coalesce: false,
                }) {
                    OpResult::Done(count) => count,
                    OpResult::Rejected(r) => return Err(format!("move rejected: {r:?}")),
                };
                Ok(CommandResult::Affected { count })
            }
            Command::RenameByKey { key, name } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(RenameObject { id, name }) {
                    OpResult::Done(changed) => Ok(CommandResult::Changed { changed }),
                    OpResult::Rejected(r) => Err(format!("rename rejected: {r:?}")),
                }
            }
            Command::SetObjectMeta {
                key,
                meta_key,
                value,
            } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(SetObjectMeta {
                    id,
                    key: meta_key,
                    value,
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("set_object_meta rejected: {r:?}")),
                }
            }
            Command::SetDocumentMeta { meta_key, value } => {
                match self.exec(SetDocumentMeta {
                    key: meta_key,
                    value,
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("set_document_meta rejected: {r:?}")),
                }
            }
            Command::ConnectByKeys {
                from_key,
                from_socket,
                to_key,
                to_socket,
            } => {
                let from_object = require_object(self, &from_key, aliases)?;
                let to_object = require_object(self, &to_key, aliases)?;
                let from_socket = SocketKey::intern(&from_socket)
                    .ok_or_else(|| format!("invalid socket `{from_socket}`"))?;
                let to_socket = SocketKey::intern(&to_socket)
                    .ok_or_else(|| format!("invalid socket `{to_socket}`"))?;
                match self.exec(ConnectSockets {
                    from_object,
                    from_socket,
                    to_object,
                    to_socket,
                }) {
                    OpResult::Done(_) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("connect rejected: {r:?}")),
                }
            }
            Command::RewireByKeys {
                from_key,
                from_socket,
                to_key,
                to_socket,
            } => {
                let from_object = require_object(self, &from_key, aliases)?;
                let to_object = require_object(self, &to_key, aliases)?;
                let from_socket = SocketKey::intern(&from_socket)
                    .ok_or_else(|| format!("invalid socket `{from_socket}`"))?;
                let to_socket = SocketKey::intern(&to_socket)
                    .ok_or_else(|| format!("invalid socket `{to_socket}`"))?;
                match self.exec(RewireSocket {
                    from_object,
                    from_socket,
                    to_object,
                    to_socket,
                }) {
                    OpResult::Done(_) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("rewire rejected: {r:?}")),
                }
            }
            Command::DisconnectByKeys {
                to_key,
                to_socket,
                from_key,
                from_socket,
            } => {
                let to_object = require_object(self, &to_key, aliases)?;
                let to_socket = SocketKey::intern(&to_socket)
                    .ok_or_else(|| format!("invalid socket `{to_socket}`"))?;
                let Some(connection) = resolve_connection_id(
                    self,
                    to_object,
                    to_socket,
                    from_key.as_deref(),
                    from_socket.as_deref(),
                    aliases,
                )?
                else {
                    return Ok(CommandResult::Changed { changed: false });
                };
                match self.exec(DisconnectSockets { connection }) {
                    OpResult::Done(()) => Ok(CommandResult::Changed { changed: true }),
                    OpResult::Rejected(r) => Err(format!("disconnect rejected: {r:?}")),
                }
            }
            Command::GroupNodesByKeys { keys, as_ref } => {
                let ids = require_objects(self, &keys, aliases)?;
                let group_id = match self.exec(GroupNodes { ids }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("group_nodes rejected: {r:?}")),
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, group_id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::PlaceNodeOnWire {
                name,
                kind,
                params,
                to_key,
                to_socket,
                from_key,
                from_socket,
                x,
                y,
                as_ref,
            } => {
                let to_object = require_object(self, &to_key, aliases)?;
                let to_socket_key = SocketKey::intern(&to_socket)
                    .ok_or_else(|| format!("invalid socket `{to_socket}`"))?;
                let connection = resolve_connection_id(
                    self,
                    to_object,
                    to_socket_key,
                    from_key.as_deref(),
                    from_socket.as_deref(),
                    aliases,
                )?
                .ok_or_else(|| format!("no matching wire into `{to_key}.{to_socket}`"))?;
                let mut spec = serde_json::Map::new();
                spec.insert("kind".to_string(), serde_json::Value::String(kind));
                if !params.is_null() {
                    spec.insert("params".to_string(), params);
                }
                let node = node_from_json(serde_json::Value::Object(spec))?;
                let id = match self.exec(PlaceNodeOnWire {
                    name,
                    node,
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    connection,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => {
                        return Err(format!("place_node_on_wire rejected: {r:?}"));
                    }
                };
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::DissolveReroute { key } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(DissolveReroute { id }) {
                    OpResult::Done(()) => Ok(CommandResult::Affected { count: 1 }),
                    OpResult::Rejected(r) => Err(format!("dissolve_reroute rejected: {r:?}")),
                }
            }
            Command::BundleWiresWithReroute {
                from_key,
                from_socket,
                targets,
                name,
                x,
                y,
                as_ref,
            } => {
                let from_object = require_object(self, &from_key, aliases)?;
                let from_socket_key = SocketKey::intern(&from_socket)
                    .ok_or_else(|| format!("unknown socket `{from_socket}`"))?;
                let filter_targets: Vec<(ObjectId, SocketKey)> = targets
                    .iter()
                    .map(|t| {
                        Ok((
                            require_object(self, &t.to_key, aliases)?,
                            SocketKey::intern(&t.to_socket)
                                .ok_or_else(|| format!("unknown socket `{}`", t.to_socket))?,
                        ))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let connections: Vec<_> = self
                    .document()
                    .connections_from(from_object)
                    .into_iter()
                    .filter(|(_, conn)| {
                        conn.from_socket == from_socket_key
                            && (filter_targets.is_empty()
                                || filter_targets.contains(&(conn.to_object, conn.to_socket)))
                    })
                    .map(|(cid, _)| cid)
                    .collect();
                if connections.is_empty() {
                    return Err(format!(
                        "no matching outgoing wires from `{from_key}.{from_socket}`"
                    ));
                }
                let created = match self.exec(SpliceReroutesOnWires {
                    bundles: vec![RerouteBundleSpec {
                        connections,
                        position: Vec2::new(x, y),
                        parent: None,
                    }],
                }) {
                    OpResult::Done(ids) => ids,
                    OpResult::Rejected(r) => {
                        return Err(format!("bundle_wires_with_reroute rejected: {r:?}"));
                    }
                };
                let id = created[0];
                if let Some(custom_name) = name
                    && !custom_name.trim().is_empty()
                {
                    let _ = self.exec(RenameObject {
                        id,
                        name: custom_name,
                    });
                }
                let res = CommandResult::ObjectCreated {
                    key: key_for_id(self, id),
                };
                bind_alias(aliases, as_ref, &res);
                Ok(res)
            }
            Command::SelectByKeys { keys } => {
                let ids = require_objects(self, &keys, aliases)?;
                let count = ids.len();
                self.select_set(ids);
                Ok(CommandResult::Affected { count })
            }
            Command::Undo => Ok(CommandResult::Changed {
                changed: self.undo(),
            }),
            Command::Redo => Ok(CommandResult::Changed {
                changed: self.redo(),
            }),
            Command::BeginTransaction { label } => Ok(CommandResult::Changed {
                changed: self.begin_transaction(label),
            }),
            Command::CommitTransaction => Ok(CommandResult::Changed {
                changed: self.commit_transaction(),
            }),
            Command::AbortTransaction => Ok(CommandResult::Changed {
                changed: self.abort_transaction(),
            }),
            Command::PlaceRelative {
                key,
                anchor_key,
                relation,
                gap,
                align,
            } => {
                if !gap.is_finite() {
                    return Err("place_relative gap must be finite".to_string());
                }
                let target_id = require_object(self, &key, aliases)?;
                let anchor_id = require_object(self, &anchor_key, aliases)?;
                if target_id == anchor_id {
                    return Err(
                        "place_relative target and anchor must be different objects".to_string()
                    );
                }
                let target_aabb = group_tight_aabb(self.document(), target_id)
                    .ok_or_else(|| format!("target `{key}` has no bounds"))?;
                let anchor_aabb = group_tight_aabb(self.document(), anchor_id)
                    .ok_or_else(|| format!("anchor `{anchor_key}` has no bounds"))?;
                let (new_min_x, new_min_y) =
                    compute_relative_origin(anchor_aabb, target_aabb, relation, gap, align);
                let delta = Vec2::new(new_min_x - target_aabb.min.x, new_min_y - target_aabb.min.y);
                let mut seen = HashSet::new();
                let mut updates = Vec::new();
                collect_unit_moves(self.document(), target_id, delta, &mut seen, &mut updates);
                if updates.is_empty() {
                    return Ok(CommandResult::Affected { count: 0 });
                }
                match self.exec(ApplyTransforms {
                    updates,
                    coalesce: false,
                }) {
                    OpResult::Done(count) => Ok(CommandResult::Affected { count }),
                    OpResult::Rejected(r) => Err(format!("place_relative rejected: {r:?}")),
                }
            }
            Command::StackLayout {
                keys,
                direction,
                gap,
                align,
                padding,
                frame_key,
                fit_frame,
            } => {
                if keys.is_empty() {
                    return Err("stack_layout requires at least one key".to_string());
                }
                if !gap.is_finite() || !padding.is_finite() || padding < 0.0 {
                    return Err("stack_layout gap must be finite and padding >= 0".to_string());
                }
                let ids = require_objects(self, &keys, aliases)?;
                let mut item_aabbs: Vec<(ObjectId, Aabb)> = Vec::with_capacity(ids.len());
                for id in ids {
                    let aabb = group_tight_aabb(self.document(), id)
                        .ok_or_else(|| "stack_layout item has no bounds".to_string())?;
                    item_aabbs.push((id, aabb));
                }
                let frame_info = if let Some(fk) = frame_key.as_deref() {
                    let fid = require_object(self, fk, aliases)?;
                    if !is_frame(self.document(), fid) {
                        return Err(format!("stack_layout frame_key `{fk}` is not a Frame"));
                    }
                    let fa = self
                        .document()
                        .world_aabb(fid)
                        .ok_or_else(|| format!("frame `{fk}` has no bounds"))?;
                    Some((fid, fa))
                } else {
                    None
                };

                let (origin_x, origin_y) = match frame_info {
                    Some((_, fa)) => (fa.min.x + padding, fa.min.y + padding),
                    None => (item_aabbs[0].1.min.x, item_aabbs[0].1.min.y),
                };

                let mut total_w = 0.0f32;
                let mut total_h = 0.0f32;
                let mut max_w = 0.0f32;
                let mut max_h = 0.0f32;
                for (idx, (_, aabb)) in item_aabbs.iter().enumerate() {
                    let w = aabb.width();
                    let h = aabb.height();
                    max_w = max_w.max(w);
                    max_h = max_h.max(h);
                    total_w += w + if idx > 0 { gap } else { 0.0 };
                    total_h += h + if idx > 0 { gap } else { 0.0 };
                }

                let (content_w, content_h) = match direction {
                    StackDirection::Row => (total_w, max_h),
                    StackDirection::Column => (max_w, total_h),
                };

                let cross_span = match (direction, frame_info, fit_frame) {
                    (StackDirection::Row, Some((_, fa)), false) => {
                        (fa.height() - padding * 2.0).max(max_h)
                    }
                    (StackDirection::Row, _, _) => max_h,
                    (StackDirection::Column, Some((_, fa)), false) => {
                        (fa.width() - padding * 2.0).max(max_w)
                    }
                    (StackDirection::Column, _, _) => max_w,
                };

                let mut seen = HashSet::new();
                let mut updates = Vec::new();
                let mut cursor_x = origin_x;
                let mut cursor_y = origin_y;
                for (id, aabb) in &item_aabbs {
                    let w = aabb.width();
                    let h = aabb.height();
                    let (nx, ny) = match direction {
                        StackDirection::Row => {
                            let y = cross_align_pos(origin_y, cross_span, h, align);
                            let pos = (cursor_x, y);
                            cursor_x += w + gap;
                            pos
                        }
                        StackDirection::Column => {
                            let x = cross_align_pos(origin_x, cross_span, w, align);
                            let pos = (x, cursor_y);
                            cursor_y += h + gap;
                            pos
                        }
                    };
                    let delta = Vec2::new(nx - aabb.min.x, ny - aabb.min.y);
                    collect_unit_moves(self.document(), *id, delta, &mut seen, &mut updates);
                }

                let started_tx = self.begin_transaction(Some("stack_layout".to_string()));
                let exec_res = (|| -> Result<usize, String> {
                    let mut affected = 0usize;
                    if !updates.is_empty() {
                        match self.exec(ApplyTransforms {
                            updates,
                            coalesce: false,
                        }) {
                            OpResult::Done(count) => affected = count,
                            OpResult::Rejected(r) => {
                                return Err(format!("stack_layout rejected: {r:?}"));
                            }
                        }
                    }
                    if let Some((frame_id, orig_fa)) = frame_info
                        && fit_frame
                    {
                        let new_w = (content_w + padding * 2.0).max(8.0);
                        let new_h = (content_h + padding * 2.0).max(8.0);
                        if (new_w - orig_fa.width()).abs() >= 0.5
                            || (new_h - orig_fa.height()).abs() >= 0.5
                        {
                            match self.exec(SetObjectSize {
                                id: frame_id,
                                width: new_w,
                                height: new_h,
                                coalesce: false,
                            }) {
                                OpResult::Done(()) => {}
                                OpResult::Rejected(crate::ops::OpReject::PollFailed) => {}
                                OpResult::Rejected(r) => {
                                    return Err(format!(
                                        "stack_layout frame resize rejected: {r:?}"
                                    ));
                                }
                            }
                        }
                        if let Some(after_fa) = self.document().world_aabb(frame_id) {
                            let dx = orig_fa.min.x - after_fa.min.x;
                            let dy = orig_fa.min.y - after_fa.min.y;
                            if (dx.abs() > 1e-4 || dy.abs() > 1e-4)
                                && let Some(mut tf) =
                                    self.document().object(frame_id).map(|o| o.transform())
                            {
                                tf.translation.x += dx;
                                tf.translation.y += dy;
                                match self.exec(ApplyTransforms {
                                    updates: vec![(frame_id, tf)],
                                    coalesce: false,
                                }) {
                                    OpResult::Done(_) | OpResult::Rejected(_) => {}
                                }
                            }
                        }
                    }
                    Ok(affected)
                })();
                match exec_res {
                    Ok(count) => {
                        if started_tx {
                            let _ = self.commit_transaction();
                        }
                        Ok(CommandResult::Affected { count })
                    }
                    Err(e) => {
                        if started_tx {
                            let _ = self.abort_transaction();
                        }
                        Err(e)
                    }
                }
            }
            Command::ImportShareCode { code, x, y, as_ref } => {
                if !x.is_finite() || !y.is_finite() {
                    return Err("import_share_code coordinates must be finite".to_string());
                }
                let graph = decode_node_share_code(&code)
                    .map_err(|e| format!("import_share_code failed: {e}"))?;
                match self.exec(ImportSharedNodes {
                    graph,
                    anchor_center: Vec2::new(x, y),
                }) {
                    OpResult::Done(ids) => {
                        let keys: Vec<String> = ids
                            .into_iter()
                            .filter_map(|id| {
                                self.document().object(id).map(|o| o.key().to_string())
                            })
                            .collect();
                        let res = CommandResult::ObjectsCreated { keys };
                        bind_alias(aliases, as_ref, &res);
                        Ok(res)
                    }
                    OpResult::Rejected(r) => Err(format!("import_share_code rejected: {r:?}")),
                }
            }
            Command::RemoveBlendLayer { key, index } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(RemoveBlendLayer { id, index }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("remove_blend_layer rejected: {r:?}")),
                }
            }
            Command::ReorderBlendLayer {
                key,
                from_index,
                to_index,
            } => {
                let id = require_object(self, &key, aliases)?;
                match self.exec(ReorderBlendLayer {
                    id,
                    from_index,
                    to_index,
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("reorder_blend_layer rejected: {r:?}")),
                }
            }
            Command::SetComicPanelFill { key, leaf_id, fill } => {
                let id = require_object(self, &key, aliases)?;
                let Some(Payload::ComicGrid(mut grid)) = self.document().object_payload(id) else {
                    return Err(format!("object `{key}` is not a comic_grid"));
                };
                if !grid.set_leaf_fill(leaf_id, fill) {
                    return Err(format!("comic_grid `{key}` has no panel leaf `{leaf_id}`"));
                }
                match self.exec(crate::ops::SetComicGrid {
                    id,
                    grid,
                    coalesce: false,
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("set_comic_panel_fill rejected: {r:?}")),
                }
            }
            Command::AsciiImageConvert {
                path,
                image_key,
                target_key,
                name,
                x,
                y,
                parent_key,
                charset,
                custom_chars,
                dither,
                width,
                height,
                brightness,
                contrast,
                invert,
                threshold,
                resize_board,
                as_ref,
            } => {
                let (bytes, default_title, auto_pos) = match (path, image_key) {
                    (Some(_), Some(_)) => {
                        return Err(
                            "ascii_image_convert accepts either `path` or `image_key`, not both"
                                .to_string(),
                        );
                    }
                    (None, None) => {
                        return Err(
                            "ascii_image_convert requires either `path` or `image_key`".to_string()
                        );
                    }
                    (Some(raw_path), None) => {
                        let resolved = fs_policy.check_read(Path::new(&raw_path))?;
                        let bytes = std::fs::read(&resolved).map_err(|e| {
                            format!("failed to read image `{}`: {e}", resolved.display())
                        })?;
                        let stem = resolved
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("ASCII");
                        (bytes, format!("{stem} (ASCII)"), None)
                    }
                    (None, Some(img_key)) => {
                        let img_id = require_object(self, &img_key, aliases)?;
                        let asset = match self.document().object_payload(img_id) {
                            Some(Payload::Image(img)) => img.asset,
                            Some(Payload::AnimatedImage(anim)) => anim.asset,
                            _ => {
                                return Err(format!("object `{img_key}` is not an image"));
                            }
                        };
                        let bytes = self
                            .document()
                            .asset_bytes(asset)
                            .ok_or_else(|| format!("missing image bytes for `{img_key}`"))?
                            .to_vec();
                        let title = self
                            .document()
                            .object(img_id)
                            .map(|o| format!("{} (ASCII)", o.name()))
                            .unwrap_or_else(|| "ASCII".to_string());
                        let pos = self
                            .document()
                            .world_aabb(img_id)
                            .map(|b| (b.max.x + 24.0, b.min.y));
                        (bytes, title, pos)
                    }
                };

                let mut opts = AsciiImageOptions {
                    charset: charset.unwrap_or_default(),
                    custom_chars: custom_chars.unwrap_or_default(),
                    dither: dither.unwrap_or_default(),
                    width: width.unwrap_or(64),
                    height,
                    brightness: brightness.unwrap_or(0.0),
                    contrast: contrast.unwrap_or(0.0),
                    invert: invert.unwrap_or(false),
                    threshold: threshold.unwrap_or(0.5),
                    resize_board,
                    ..AsciiImageOptions::default()
                };

                if let Some(tkey) = target_key {
                    let tid = require_object(self, &tkey, aliases)?;
                    let Some(Payload::AsciiArtboard(mut board)) =
                        self.document().object_payload(tid)
                    else {
                        return Err(format!("object `{tkey}` is not an ascii_artboard"));
                    };
                    if board.cell_height > 0.0 {
                        opts.cell_aspect = (board.cell_width / board.cell_height).clamp(0.2, 2.0);
                    }
                    let (w, h, cells) = image_bytes_to_ascii_grid(&bytes, &opts)?;
                    let before = board.clone();
                    apply_ascii_grid_to_board(&mut board, w, h, cells, resize_board);
                    let changed = board != before;
                    if changed {
                        match self.exec(crate::ops::SetAsciiArtboard {
                            id: tid,
                            ascii: board,
                            coalesce: false,
                        }) {
                            OpResult::Done(()) => {}
                            OpResult::Rejected(r) => {
                                return Err(format!("ascii_image_convert rejected: {r:?}"));
                            }
                        }
                    }
                    Ok(CommandResult::Changed { changed })
                } else {
                    let mut board = AsciiArtboard::new();
                    if board.cell_height > 0.0 {
                        opts.cell_aspect = (board.cell_width / board.cell_height).clamp(0.2, 2.0);
                    }
                    let (w, h, cells) = image_bytes_to_ascii_grid(&bytes, &opts)?;
                    apply_ascii_grid_to_board(&mut board, w, h, cells, true);
                    board.set_title(name.as_deref().unwrap_or(&default_title));
                    let parent = match parent_key {
                        Some(pk) => Some(require_object(self, &pk, aliases)?),
                        None => None,
                    };
                    let (px, py) = match (x, y, auto_pos) {
                        (Some(xv), Some(yv), _) => (xv, yv),
                        (Some(xv), None, Some((_, ay))) => (xv, ay),
                        (None, Some(yv), Some((ax, _))) => (ax, yv),
                        (None, None, Some((ax, ay))) => (ax, ay),
                        (xv, yv, None) => (xv.unwrap_or(0.0), yv.unwrap_or(0.0)),
                    };
                    let obj_name = name.unwrap_or(default_title);
                    match self.exec(AddObject {
                        name: obj_name,
                        object: NewObject::AsciiArtboard(board),
                        transform: Transform2D {
                            translation: Vec2::new(px, py),
                            ..Transform2D::IDENTITY
                        },
                        parent,
                    }) {
                        OpResult::Done(id) => {
                            let key = self
                                .document()
                                .object(id)
                                .map(|o| o.key().to_string())
                                .unwrap_or_default();
                            if let Some(alias) = as_ref {
                                aliases.insert(alias, vec![key.clone()]);
                            }
                            Ok(CommandResult::ObjectCreated { key })
                        }
                        OpResult::Rejected(r) => Err(format!("ascii_image_convert rejected: {r:?}")),
                    }
                }
            }
            Command::AsciiEdit {
                key,
                op,
                x,
                y,
                x1,
                y1,
                width,
                height,
                text,
                stamp,
                font,
                style,
                ch,
                padding,
                resize_to_fit,
            } => {
                let id = require_object(self, &key, aliases)?;
                let Some(Payload::AsciiArtboard(mut board)) = self.document().object_payload(id)
                else {
                    return Err(format!("object `{key}` is not an ascii_artboard"));
                };
                let before = board.clone();
                let x0 = x.unwrap_or(0);
                let y0 = y.unwrap_or(0);
                let bx1 = x1.unwrap_or(x0);
                let by1 = y1.unwrap_or(y0);
                let box_style = style.unwrap_or(AsciiBoxStyle::Light);
                let glyph = ch
                    .as_deref()
                    .and_then(|s| s.chars().next())
                    .unwrap_or(board.primary_char);

                match op.trim().to_ascii_lowercase().as_str() {
                    "banner" => {
                        let txt = text.as_deref().unwrap_or("");
                        stamp_ascii_banner(
                            &mut board,
                            x0,
                            y0,
                            txt,
                            font.unwrap_or_default(),
                            resize_to_fit.unwrap_or(true),
                        );
                    }
                    "stamp" => {
                        let sid = stamp
                            .as_deref()
                            .ok_or_else(|| "ascii_edit op `stamp` requires `stamp` id".to_string())?;
                        let st = find_ascii_ui_stamp(sid)
                            .ok_or_else(|| format!("unknown ascii UI stamp `{sid}`"))?;
                        stamp_ascii_ui(&mut board, x0, y0, st, box_style);
                    }
                    "arrow" => draw_arrow(&mut board, x0, y0, bx1, by1, box_style),
                    "line" => draw_line_styled(&mut board, x0, y0, bx1, by1, glyph, box_style),
                    "rect" => draw_rect(&mut board, x0, y0, bx1, by1, box_style),
                    "fill_rect" => draw_filled_rect(&mut board, x0, y0, bx1, by1, glyph, box_style),
                    "ellipse" => draw_ellipse(&mut board, x0, y0, bx1, by1, glyph),
                    "diamond" => draw_diamond(&mut board, x0, y0, bx1, by1, glyph),
                    "table" => draw_table_sized(&mut board, x0, y0, bx1, by1, box_style),
                    "tree" => draw_tree_template(&mut board, x0, y0, box_style),
                    "paste" => {
                        let txt = text.as_deref().unwrap_or("");
                        board.paste_text(x0, y0, txt);
                    }
                    "flip_h" => {
                        board.flip_horizontal();
                    }
                    "flip_v" => {
                        board.flip_vertical();
                    }
                    "trim" => {
                        board.trim_to_content(padding.unwrap_or(1));
                    }
                    "clear" => {
                        let (w, h) = (board.grid_width, board.grid_height);
                        if w > 0 && h > 0 {
                            board.clear_region((0, 0), (w - 1, h - 1));
                        }
                    }
                    "resize" => {
                        let nw = width.unwrap_or(board.grid_width);
                        let nh = height.unwrap_or(board.grid_height);
                        board.resize_grid(nw, nh);
                    }
                    other => {
                        return Err(format!("unknown ascii_edit op `{other}`"));
                    }
                }

                let changed = board != before;
                if changed {
                    match self.exec(crate::ops::SetAsciiArtboard {
                        id,
                        ascii: board,
                        coalesce: false,
                    }) {
                        OpResult::Done(()) => {}
                        OpResult::Rejected(r) => {
                            return Err(format!("ascii_edit rejected: {r:?}"));
                        }
                    }
                }
                Ok(CommandResult::Changed { changed })
            }
            Command::AsciiLayer {
                key,
                action,
                layer_id,
                name,
                layer_type,
                x,
                y,
                width,
                height,
                x1,
                y1,
                fill,
                stroke,
                border_radius,
                shadow,
                merge_junctions,
                elbow,
                arrow_start,
                arrow_end,
                text,
                align,
                banner_font,
                stamp,
                visible,
                locked,
                to_index,
            } => {
                let id = require_object(self, &key, aliases)?;
                let Some(Payload::AsciiArtboard(mut board)) = self.document().object_payload(id)
                else {
                    return Err(format!("object `{key}` is not an ascii_artboard"));
                };
                let before = board.clone();
                let parse_opt_stroke_char = |s: &str| -> Option<char> {
                    let t = s.trim();
                    if t.is_empty() || t.eq_ignore_ascii_case("none") {
                        None
                    } else {
                        t.chars().find(|c| !c.is_control())
                    }
                };
                let parse_opt_banner = |s: &str| -> Option<AsciiBannerFont> {
                    let t = s.trim();
                    if t.is_empty() || t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("plain") {
                        None
                    } else {
                        Some(AsciiBannerFont::parse(t))
                    }
                };
                let parse_box_style = |s: Option<&str>| -> AsciiBoxStyle {
                    s.map(AsciiBoxStyle::parse).unwrap_or_default()
                };

                match action.trim().to_ascii_lowercase().as_str() {
                    "add" => {
                        let ltype = layer_type.as_deref().unwrap_or("rect").to_ascii_lowercase();
                        let lx = x.unwrap_or(1);
                        let ly = y.unwrap_or(1);
                        let lw = width.unwrap_or(12).max(1);
                        let lh = height.unwrap_or(6).max(1);
                        let kind = match ltype.as_str() {
                            "rect" => AsciiLayerKind::Rect {
                                x: lx,
                                y: ly,
                                width: lw,
                                height: lh,
                                fill: fill
                                    .as_deref()
                                    .map(AsciiFill::parse_shorthand)
                                    .unwrap_or(AsciiFill::None),
                                stroke: stroke
                                    .as_deref()
                                    .map(AsciiStroke::parse_shorthand)
                                    .unwrap_or_default(),
                                border_radius: border_radius.unwrap_or(0),
                                shadow: shadow.unwrap_or(false),
                                merge_junctions: merge_junctions.unwrap_or(true),
                            },
                            "ellipse" => AsciiLayerKind::Ellipse {
                                x: lx,
                                y: ly,
                                width: lw,
                                height: lh,
                                fill: fill
                                    .as_deref()
                                    .map(AsciiFill::parse_shorthand)
                                    .unwrap_or(AsciiFill::None),
                                stroke: stroke
                                    .as_deref()
                                    .map(parse_opt_stroke_char)
                                    .unwrap_or(Some('o')),
                            },
                            "diamond" => AsciiLayerKind::Diamond {
                                x: lx,
                                y: ly,
                                width: lw,
                                height: lh,
                                fill: fill
                                    .as_deref()
                                    .map(AsciiFill::parse_shorthand)
                                    .unwrap_or(AsciiFill::None),
                                stroke: stroke
                                    .as_deref()
                                    .map(parse_opt_stroke_char)
                                    .unwrap_or(Some('*')),
                            },
                            "line" | "arrow" => AsciiLayerKind::Line {
                                x0: lx,
                                y0: ly,
                                x1: x1.unwrap_or(lx + lw as i32 - 1),
                                y1: y1.unwrap_or(ly),
                                stroke: stroke
                                    .as_deref()
                                    .map(AsciiStroke::parse_shorthand)
                                    .unwrap_or_default(),
                                elbow: elbow.unwrap_or(ltype == "arrow"),
                                arrow_start: arrow_start.unwrap_or(false),
                                arrow_end: arrow_end.unwrap_or(ltype == "arrow"),
                                merge_junctions: merge_junctions.unwrap_or(true),
                            },
                            "text" | "banner" => AsciiLayerKind::Text {
                                x: lx,
                                y: ly,
                                width: width.unwrap_or(0),
                                text: text.unwrap_or_else(|| "Text".to_string()),
                                align: align.unwrap_or_default(),
                                banner_font: banner_font
                                    .as_deref()
                                    .and_then(parse_opt_banner)
                                    .or_else(|| (ltype == "banner").then_some(AsciiBannerFont::Block)),
                            },
                            "table" => AsciiLayerKind::Table {
                                x: lx,
                                y: ly,
                                width: lw,
                                height: lh,
                                cols: 0,
                                rows: 0,
                                style: parse_box_style(stroke.as_deref()),
                                fill: fill
                                    .as_deref()
                                    .map(AsciiFill::parse_shorthand)
                                    .unwrap_or(AsciiFill::Blank),
                            },
                            "stamp" => AsciiLayerKind::Stamp {
                                x: lx,
                                y: ly,
                                stamp_id: stamp.unwrap_or_else(|| "card".to_string()),
                                style: parse_box_style(stroke.as_deref()),
                                fill: fill
                                    .as_deref()
                                    .map(AsciiFill::parse_shorthand)
                                    .unwrap_or(AsciiFill::Blank),
                            },
                            other => return Err(format!("unknown ascii_layer type `{other}`")),
                        };
                        let label = name.unwrap_or_else(|| ltype.clone());
                        let new_id = board.add_layer(label, kind);
                        if let Some(layer) = board.layer_mut(new_id) {
                            if let Some(v) = visible {
                                layer.visible = v;
                            }
                            if let Some(l) = locked {
                                layer.locked = l;
                            }
                        }
                        board.recompute_cells();
                    }
                    "update" => {
                        let lid = layer_id.ok_or_else(|| {
                            "ascii_layer `update` requires `layer_id`".to_string()
                        })?;
                        let Some(layer) = board.layer_mut(lid) else {
                            return Err(format!("ascii layer `{lid}` not found"));
                        };
                        if let Some(n) = name {
                            layer.name = n;
                        }
                        if let Some(v) = visible {
                            layer.visible = v;
                        }
                        if let Some(l) = locked {
                            layer.locked = l;
                        }
                        if x.is_some() || y.is_some() || width.is_some() || height.is_some() {
                            let (bx, by, bw, bh) = layer.bounds();
                            layer.set_bounds(
                                x.unwrap_or(bx),
                                y.unwrap_or(by),
                                width.unwrap_or(bw),
                                height.unwrap_or(bh),
                            );
                        }
                        match &mut layer.kind {
                            AsciiLayerKind::Rect {
                                fill: lf,
                                stroke: ls,
                                border_radius: lr,
                                shadow: lsh,
                                merge_junctions: lm,
                                ..
                            } => {
                                if let Some(f) = fill.as_deref() {
                                    *lf = AsciiFill::parse_shorthand(f);
                                }
                                if let Some(s) = stroke.as_deref() {
                                    *ls = AsciiStroke::parse_shorthand(s);
                                }
                                if let Some(r) = border_radius {
                                    *lr = r;
                                }
                                if let Some(sh) = shadow {
                                    *lsh = sh;
                                }
                                if let Some(m) = merge_junctions {
                                    *lm = m;
                                }
                            }
                            AsciiLayerKind::Ellipse {
                                fill: lf,
                                stroke: ls,
                                ..
                            }
                            | AsciiLayerKind::Diamond {
                                fill: lf,
                                stroke: ls,
                                ..
                            } => {
                                if let Some(f) = fill.as_deref() {
                                    *lf = AsciiFill::parse_shorthand(f);
                                }
                                if let Some(s) = stroke.as_deref() {
                                    *ls = parse_opt_stroke_char(s);
                                }
                            }
                            AsciiLayerKind::Line {
                                x1: lx1,
                                y1: ly1,
                                stroke: ls,
                                elbow: le,
                                arrow_start: las,
                                arrow_end: lae,
                                merge_junctions: lm,
                                ..
                            } => {
                                if let Some(v) = x1 {
                                    *lx1 = v;
                                }
                                if let Some(v) = y1 {
                                    *ly1 = v;
                                }
                                if let Some(s) = stroke.as_deref() {
                                    *ls = AsciiStroke::parse_shorthand(s);
                                }
                                if let Some(v) = elbow {
                                    *le = v;
                                }
                                if let Some(v) = arrow_start {
                                    *las = v;
                                }
                                if let Some(v) = arrow_end {
                                    *lae = v;
                                }
                                if let Some(v) = merge_junctions {
                                    *lm = v;
                                }
                            }
                            AsciiLayerKind::Text {
                                text: lt,
                                align: la,
                                banner_font: lbf,
                                ..
                            } => {
                                if let Some(t) = text {
                                    *lt = t;
                                }
                                if let Some(a) = align {
                                    *la = a;
                                }
                                if let Some(bf) = banner_font.as_deref() {
                                    *lbf = parse_opt_banner(bf);
                                }
                            }
                            AsciiLayerKind::Table {
                                style: ls,
                                fill: lf,
                                ..
                            }
                            | AsciiLayerKind::Stamp {
                                style: ls,
                                fill: lf,
                                ..
                            } => {
                                if let Some(s) = stroke.as_deref() {
                                    *ls = AsciiBoxStyle::parse(s);
                                }
                                if let Some(f) = fill.as_deref() {
                                    *lf = AsciiFill::parse_shorthand(f);
                                }
                            }
                            AsciiLayerKind::Image { .. } | AsciiLayerKind::Paint { .. } => {}
                        }
                        board.recompute_cells();
                    }
                    "delete" | "remove" => {
                        let lid = layer_id.ok_or_else(|| {
                            "ascii_layer `delete` requires `layer_id`".to_string()
                        })?;
                        board.remove_layer(lid);
                    }
                    "duplicate" => {
                        let lid = layer_id.ok_or_else(|| {
                            "ascii_layer `duplicate` requires `layer_id`".to_string()
                        })?;
                        board.duplicate_layer(lid, 2, 1);
                    }
                    "reorder" => {
                        let lid = layer_id.ok_or_else(|| {
                            "ascii_layer `reorder` requires `layer_id`".to_string()
                        })?;
                        let idx = to_index.ok_or_else(|| {
                            "ascii_layer `reorder` requires `to_index`".to_string()
                        })?;
                        board.reorder_layer(lid, idx);
                    }
                    "flatten" => {
                        board.flatten_layers();
                    }
                    other => return Err(format!("unknown ascii_layer action `{other}`")),
                }

                let changed = board != before;
                if changed {
                    match self.exec(crate::ops::SetAsciiArtboard {
                        id,
                        ascii: board,
                        coalesce: false,
                    }) {
                        OpResult::Done(()) => {}
                        OpResult::Rejected(r) => {
                            return Err(format!("ascii_layer rejected: {r:?}"));
                        }
                    }
                }
                Ok(CommandResult::Changed { changed })
            }
        }
    }
}

fn cross_align_pos(start: f32, anchor_span: f32, target_span: f32, align: CrossAlign) -> f32 {
    match align {
        CrossAlign::Start => start,
        CrossAlign::Center => start + (anchor_span - target_span) * 0.5,
        CrossAlign::End => start + (anchor_span - target_span),
    }
}

fn compute_relative_origin(
    anchor: Aabb,
    target: Aabb,
    relation: RelativePlacement,
    gap: f32,
    align: CrossAlign,
) -> (f32, f32) {
    let aw = anchor.width();
    let ah = anchor.height();
    let tw = target.width();
    let th = target.height();
    match relation {
        RelativePlacement::RightOf => (
            anchor.max.x + gap,
            cross_align_pos(anchor.min.y, ah, th, align),
        ),
        RelativePlacement::LeftOf => (
            anchor.min.x - gap - tw,
            cross_align_pos(anchor.min.y, ah, th, align),
        ),
        RelativePlacement::Below => (
            cross_align_pos(anchor.min.x, aw, tw, align),
            anchor.max.y + gap,
        ),
        RelativePlacement::Above => (
            cross_align_pos(anchor.min.x, aw, tw, align),
            anchor.min.y - gap - th,
        ),
        RelativePlacement::InsideCenter => (
            anchor.min.x + (aw - tw) * 0.5,
            anchor.min.y + (ah - th) * 0.5,
        ),
        RelativePlacement::InsideTopLeft => (anchor.min.x + gap, anchor.min.y + gap),
        RelativePlacement::InsideTopRight => (anchor.max.x - gap - tw, anchor.min.y + gap),
        RelativePlacement::InsideBottomLeft => (anchor.min.x + gap, anchor.max.y - gap - th),
        RelativePlacement::InsideBottomRight => (anchor.max.x - gap - tw, anchor.max.y - gap - th),
    }
}

fn collect_unit_moves(
    document: &Document,
    unit_id: ObjectId,
    delta: Vec2,
    seen: &mut HashSet<ObjectId>,
    updates: &mut Vec<(ObjectId, Transform2D)>,
) {
    if delta.x.abs() <= 1e-4 && delta.y.abs() <= 1e-4 {
        return;
    }
    for id in expand_frame_members(document, &[unit_id]) {
        if !seen.insert(id) {
            continue;
        }
        let Some(mut tf) = document.object(id).map(|o| o.transform()) else {
            continue;
        };
        tf.translation.x += delta.x;
        tf.translation.y += delta.y;
        updates.push((id, tf));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::SessionEvent;
    use crate::ops::CommittedEdit;

    #[test]
    fn json_commands_transactions_and_events_round_trip() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        session.set_event_recording(true);

        let batch: Vec<Command> = serde_json::from_str(
            r#"[
                { "cmd": "begin_transaction", "label": "script" },
                { "cmd": "add_rect", "name": "BoxA", "x": 10.0, "y": 20.0, "width": 100.0, "height": 60.0 },
                { "cmd": "add_text", "name": "LabelA", "text": "Hello", "x": 15.0, "y": 25.0 },
                { "cmd": "set_document_meta", "meta_key": "plugin.script", "value": { "runs": 1 } },
                { "cmd": "commit_transaction" }
            ]"#,
        )
        .unwrap();

        let mut keys = Vec::new();
        for cmd in batch {
            if let CommandResult::ObjectCreated { key } = session.dispatch_command(cmd).unwrap() {
                keys.push(key);
            }
        }
        assert_eq!(keys.len(), 2);
        assert_eq!(session.document().object_count(), 2);
        assert!(session.document().object_by_key(&keys[0]).is_some());
        assert_eq!(session.history().len(), 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::Transaction)
        );

        assert!(session.undo());
        assert_eq!(session.document().object_count(), 0);
        assert!(session.document().object_by_key(&keys[0]).is_none());
        assert!(session.document().meta_get("plugin.script").is_none());

        assert!(session.redo());
        assert_eq!(session.document().object_count(), 2);
        assert!(session.document().object_by_key(&keys[0]).is_some());
        assert_eq!(
            session.document().meta_get("plugin.script"),
            Some(&serde_json::json!({ "runs": 1 }))
        );

        assert!(session.begin_transaction(Some("aborted".to_string())));
        session
            .dispatch_command(Command::RenameByKey {
                key: keys[0].clone(),
                name: "ShouldRevert".to_string(),
            })
            .unwrap();
        session
            .dispatch_command(Command::SetObjectMeta {
                key: keys[0].clone(),
                meta_key: "plugin.tag".to_string(),
                value: Some(serde_json::json!("temp")),
            })
            .unwrap();
        assert!(session.abort_transaction());
        let box_id = session.document().object_by_key(&keys[0]).unwrap();
        assert_eq!(session.document().object(box_id).unwrap().name(), "BoxA");
        assert!(
            session
                .document()
                .object(box_id)
                .unwrap()
                .meta_get("plugin.tag")
                .is_none()
        );

        let events = session.drain_events();
        assert!(events.iter().any(|e| matches!(
            e,
            SessionEvent::Committed {
                kind: CommittedEdit::Transaction,
                ..
            }
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SessionEvent::Undone {
                kind: CommittedEdit::Transaction,
                ..
            }
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SessionEvent::Redone {
                kind: CommittedEdit::Transaction,
                ..
            }
        )));
    }

    #[test]
    fn batch_aliases_create_every_payload_kind_and_patch() {
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        // 1x1 transparent PNG
        let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let svg_str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><rect width="24" height="24" fill="red"/></svg>"#;

        let batch_json = serde_json::json!([
            { "cmd": "add_frame", "name": "Board", "x": 0.0, "y": 0.0, "width": 800.0, "height": 600.0, "as": "board" },
            { "cmd": "add_rect", "name": "R1", "x": 20.0, "y": 20.0, "width": 100.0, "height": 80.0, "parent_key": "$board", "as": "r1" },
            { "cmd": "add_ellipse", "name": "E1", "x": 60.0, "y": 40.0, "width": 100.0, "height": 80.0, "parent_key": "$board", "as": "e1" },
            { "cmd": "add_polygon", "name": "Poly", "sides": 6, "x": 200.0, "y": 20.0, "width": 60.0, "height": 60.0, "as": "poly" },
            { "cmd": "add_line", "name": "Arrow", "from": [10.0, 10.0], "to": [110.0, 50.0], "arrow_end": true, "as": "arrow" },
            { "cmd": "add_image", "name": "Img", "bytes_base64": png_b64, "x": 300.0, "y": 20.0, "as": "img" },
            { "cmd": "add_svg", "name": "Icon", "svg": svg_str, "width": 32.0, "height": 32.0, "x": 340.0, "y": 20.0, "as": "svg" },
            { "cmd": "add_object", "name": "MD", "kind": "markdown", "data": { "markdown": "# Title", "filename": "readme.md" }, "x": 20.0, "y": 200.0, "as": "md" },
            { "cmd": "add_object", "name": "Code", "kind": "code_block", "data": { "code": "let x = 1;", "language": "rust" }, "x": 20.0, "y": 320.0, "as": "code" },
            { "cmd": "add_object", "name": "BM", "kind": "bookmark", "data": { "label": "Milestone" }, "x": 20.0, "y": 420.0, "as": "bm" },
            { "cmd": "add_object", "name": "Todo", "kind": "todo_list", "data": { "title": "Tasks" }, "x": 200.0, "y": 200.0, "as": "todo" },
            { "cmd": "add_object", "name": "Sched", "kind": "scheduled_tasks", "data": { "title": "Timeline" }, "x": 200.0, "y": 320.0, "as": "sched" },
            { "cmd": "add_object", "name": "Copy", "kind": "copy_files", "data": { "label": "Sync" }, "x": 200.0, "y": 440.0, "as": "cf" },
            { "cmd": "add_object", "name": "Ascii", "kind": "ascii_artboard", "data": { "title": "Diagram" }, "x": 420.0, "y": 200.0, "as": "ascii" },
            { "cmd": "add_object", "name": "Comic", "kind": "comic_grid", "x": 420.0, "y": 360.0, "as": "comic" },
            { "cmd": "patch_object", "key": "$md", "patch": { "markdown": "# Updated" } },
            { "cmd": "set_transform", "key": "$poly", "x": 220.0, "y": 30.0, "rotation": 0.5 },
            { "cmd": "set_size", "key": "$r1", "width": 140.0, "height": 90.0 },
            { "cmd": "set_url", "key": "$r1", "url": "https://duckx.dev" },
            { "cmd": "align_by_keys", "keys": ["$r1", "$e1"], "kind": "top", "target": "selection" },
            { "cmd": "nudge_by_keys", "keys": ["$poly"], "dx": 5.0, "dy": -5.0 },
            { "cmd": "reorder_by_keys", "keys": ["$r1"], "movement": "front" },
            { "cmd": "duplicate_by_keys", "keys": ["$poly"], "offset_x": 40.0, "offset_y": 0.0, "as": "poly_dup" },
            { "cmd": "group_by_keys", "keys": ["$poly", "$poly_dup[0]"], "as": "grp" },
            { "cmd": "ungroup_by_key", "key": "$grp", "as": "ungrouped" },
            { "cmd": "pathfinder", "op": "unite", "keys": ["$r1", "$e1"], "as": "united" },
            { "cmd": "make_clipping_mask", "keys": ["$united[0]", "$img"], "as": "clip" },
            { "cmd": "release_clipping_mask", "key": "$clip" }
        ]);

        let cmds: Vec<Command> = serde_json::from_value(batch_json).unwrap();
        let results = session.dispatch_batch(cmds).unwrap();
        assert!(results.len() >= 27);

        let report = crate::inspect_document(session.document(), true);
        assert!(report.items.iter().any(|i| i.kind == "markdown"));
        assert!(report.items.iter().any(|i| i.kind == "code_block"));
        assert!(report.items.iter().any(|i| i.kind == "bookmark"));
        assert!(report.items.iter().any(|i| i.kind == "todo_list"));
        assert!(report.items.iter().any(|i| i.kind == "scheduled_tasks"));
        assert!(report.items.iter().any(|i| i.kind == "copy_files"));
        assert!(report.items.iter().any(|i| i.kind == "ascii_artboard"));
        assert!(report.items.iter().any(|i| i.kind == "comic_grid"));
        assert!(report.items.iter().any(|i| i.kind == "image"));
        assert!(report.items.iter().any(|i| i.kind == "svg"));
    }

    #[test]
    fn set_comic_panel_fill_and_add_object_with_leaf_fill() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let red = Rgba::new(0.9, 0.1, 0.2, 1.0);
        let blue = Rgba::new(0.1, 0.3, 0.95, 1.0);
        let base = Rgba::new(1.0, 1.0, 1.0, 1.0);

        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "add_object",
                "name": "Comic",
                "kind": "comic_grid",
                "data": {
                    "fill": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 },
                    "root": {
                        "type": "cut",
                        "id": 1,
                        "vertical": true,
                        "angle_deg": 0.0,
                        "t": 0.5,
                        "left": { "type": "leaf", "id": 2, "fill": { "r": 0.9, "g": 0.1, "b": 0.2, "a": 1.0 } },
                        "right": { "type": "leaf", "id": 3 }
                    },
                    "next_node_id": 4
                },
                "as": "comic"
            },
            {
                "cmd": "set_comic_panel_fill",
                "key": "$comic",
                "leaf_id": 3,
                "fill": { "r": 0.1, "g": 0.3, "b": 0.95, "a": 1.0 }
            }
        ]))
        .unwrap();
        let results = session.dispatch_batch(batch).unwrap();
        assert_eq!(results.len(), 2);

        let comic_id = session.document().objects_by_name("Comic")[0];
        let Payload::ComicGrid(grid) = session.document().object_payload(comic_id).unwrap() else {
            panic!("expected comic grid");
        };
        assert_eq!(grid.leaf_fill(2), Some(red));
        assert_eq!(grid.leaf_fill(3), Some(blue));

        // Undo restores leaf 3 back to None (inheriting grid.fill).
        assert!(session.undo());
        let Payload::ComicGrid(undone) = session.document().object_payload(comic_id).unwrap()
        else {
            panic!("expected comic grid");
        };
        assert_eq!(undone.leaf_fill(2), Some(red));
        assert_eq!(undone.leaf_fill(3), None);
        assert_eq!(undone.effective_leaf_fill(3), base);

        // Redo reapplies leaf 3 blue, then clear with null/omitted fill.
        assert!(session.redo());
        let real_key = key_for_id(&session, comic_id);
        let clear_cmds: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "set_comic_panel_fill", "key": real_key, "leaf_id": 3, "fill": null }
        ]))
        .unwrap();
        session.dispatch_batch(clear_cmds).unwrap();
        let Payload::ComicGrid(cleared) = session.document().object_payload(comic_id).unwrap()
        else {
            panic!("expected comic grid");
        };
        assert_eq!(cleared.leaf_fill(3), None);

        // Invalid leaf_id returns an error.
        let bad_cmds: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "set_comic_panel_fill", "key": real_key, "leaf_id": 999, "fill": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 } }
        ]))
        .unwrap();
        assert!(session.dispatch_batch(bad_cmds).is_err());
    }

    #[test]
    fn ascii_image_convert_and_edit_commands_work() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let img = image::RgbaImage::from_fn(16, 8, |x, _y| {
            let v = if x < 8 { 0 } else { 255 };
            image::Rgba([v, v, v, 255])
        });
        let mut png_bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let OpResult::Done(img_id) = session.exec(AddObject {
            name: "SampleImg".into(),
            object: NewObject::Image {
                bytes: png_bytes,
                width: 16.0,
                height: 8.0,
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        let img_key = key_for_id(&session, img_id);

        let cmds: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "ascii_image_convert",
                "image_key": img_key,
                "charset": "blocks",
                "width": 16,
                "height": 6,
                "name": "Converted",
                "as": "board"
            },
            {
                "cmd": "ascii_edit",
                "key": "$board",
                "op": "arrow",
                "x": 0,
                "y": 0,
                "x1": 5,
                "y1": 0,
                "style": "ascii"
            },
            {
                "cmd": "ascii_edit",
                "key": "$board",
                "op": "stamp",
                "stamp": "badge",
                "x": 0,
                "y": 2
            },
            {
                "cmd": "ascii_edit",
                "key": "$board",
                "op": "flip_h"
            },
            {
                "cmd": "ascii_edit",
                "key": "$board",
                "op": "trim",
                "padding": 1
            }
        ]))
        .unwrap();
        let results = session.dispatch_batch(cmds).unwrap();
        assert_eq!(results.len(), 5);
        let CommandResult::ObjectCreated { key: board_key } = &results[0] else {
            panic!("expected ObjectCreated");
        };
        let board_id = session.document().object_by_key(board_key).unwrap();
        let Payload::AsciiArtboard(board) = session.document().object_payload(board_id).unwrap()
        else {
            panic!("expected ascii artboard");
        };
        assert!(board.cells.iter().any(|&c| c != ' '));
        assert!(session.undo()); // undoes trim
    }

    #[test]
    fn ascii_layer_command_adds_updates_reorders_and_undoes() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(board_id) = session.exec(AddObject {
            name: "Layered".into(),
            object: NewObject::AsciiArtboard(AsciiArtboard::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ascii");
        };
        let key = key_for_id(&session, board_id);
        let cmds: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "ascii_layer",
                "key": key,
                "action": "add",
                "layer_type": "rect",
                "name": "Card",
                "x": 2, "y": 2, "width": 12, "height": 6,
                "fill": "░",
                "stroke": "light",
                "border_radius": 1,
                "shadow": true
            },
            {
                "cmd": "ascii_layer",
                "key": key,
                "action": "update",
                "layer_id": 1,
                "stroke": "#",
                "border_radius": 0
            },
            {
                "cmd": "ascii_layer",
                "key": key,
                "action": "add",
                "layer_type": "rect",
                "name": "GradCard",
                "x": 16, "y": 2, "width": 7, "height": 3,
                "fill": "gradient:horizontal:█▓▒░ ",
                "stroke": "light"
            },
            {
                "cmd": "ascii_layer",
                "key": key,
                "action": "add",
                "layer_type": "text",
                "name": "Label",
                "x": 4, "y": 4,
                "text": "HI"
            }
        ]))
        .unwrap();
        session.dispatch_batch(cmds).unwrap();
        let Payload::AsciiArtboard(board) = session.document().object_payload(board_id).unwrap()
        else {
            panic!("expected ascii");
        };
        assert_eq!(board.layers.len(), 3);
        assert_eq!(board.char_at(2, 2), '#');
        assert_eq!(board.char_at(4, 4), 'H');
        assert_eq!(board.char_at(17, 3), '█');
        assert_eq!(board.char_at(18, 3), '▓');
        assert_eq!(board.char_at(19, 3), '▒');
        assert_eq!(board.char_at(20, 3), '░');
        assert_eq!(board.char_at(21, 3), ' ');
        assert!(session.undo());
    }

    #[test]
    fn batch_node_graph_multi_input_and_atomic_rollback() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let graph_cmds: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_node", "name": "V1", "kind": "value", "params": { "value": 2.0 }, "as": "v1" },
            { "cmd": "add_node", "name": "V2", "kind": "value", "params": { "value": 3.0 }, "as": "v2" },
            { "cmd": "add_node", "name": "Sum", "kind": "sum", "as": "sum" },
            { "cmd": "add_node", "name": "Out", "kind": "output", "as": "out" },
            { "cmd": "connect_by_keys", "from_key": "$v1", "from_socket": "value", "to_key": "$sum", "to_socket": "values" },
            { "cmd": "connect_by_keys", "from_key": "$v2", "from_socket": "value", "to_key": "$sum", "to_socket": "values" },
            { "cmd": "connect_by_keys", "from_key": "$sum", "from_socket": "sum", "to_key": "$out", "to_socket": "input" },
            { "cmd": "disconnect_by_keys", "to_key": "$sum", "to_socket": "values", "from_key": "$v1", "from_socket": "value" },
            { "cmd": "add_node", "name": "Color", "kind": "color", "params": { "r": 0.39, "g": 0.59, "b": 0.78, "a": 1.0 }, "as": "rgb" },
            { "cmd": "add_node", "name": "Sink", "kind": "image_output", "as": "sink" },
            { "cmd": "connect_by_keys", "from_key": "$rgb", "from_socket": "image", "to_key": "$sink", "to_socket": "image" },
            { "cmd": "place_node_on_wire", "name": "Inv", "kind": "invert", "params": { "amount": 0.5 }, "to_key": "$sink", "to_socket": "image", "as": "inv" },
            { "cmd": "patch_object", "key": "$inv", "patch": { "params": { "amount": 0.8 } } },
            { "cmd": "group_nodes_by_keys", "keys": ["$rgb", "$inv"], "as": "ng" }
        ]))
        .unwrap();

        let results = session.dispatch_batch(graph_cmds).unwrap();
        // Sum still has wire from V2 after targeted disconnect of V1,
        // and GroupNodes adds GroupOutput boundary wiring (total 5 live wires).
        assert_eq!(session.document().connection_count(), 5);
        let CommandResult::ObjectCreated { key: sum_key } = &results[2] else {
            panic!("expected Sum key");
        };
        let sum_id = session.document().object_by_key(sum_key).unwrap();
        assert_eq!(session.document().connections_to(sum_id).len(), 1);

        let before_count = session.document().object_count();
        let failing: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_rect", "name": "Temp", "width": 10.0, "height": 10.0 },
            { "cmd": "delete_by_keys", "keys": ["missing_key"] }
        ]))
        .unwrap();
        assert!(
            session
                .dispatch_batch_atomic(failing, Some("fail".to_string()))
                .is_err()
        );
        assert_eq!(session.document().object_count(), before_count);

        let mut blend_session = Session::new(Vec2::new(800.0, 600.0));
        let blend_cmds: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_node", "name": "Base", "kind": "color", "params": { "r": 0.04, "g": 0.08, "b": 0.12, "a": 1.0 }, "as": "base" },
            { "cmd": "add_node", "name": "L1", "kind": "color", "params": { "r": 0.78, "g": 0.0, "b": 0.0, "a": 1.0 }, "as": "l1" },
            { "cmd": "add_node", "name": "L2", "kind": "color", "params": { "r": 0.0, "g": 0.78, "b": 0.0, "a": 1.0 }, "as": "l2" },
            { "cmd": "add_node", "name": "Mask2", "kind": "value", "params": { "value": 80.0 }, "as": "m2" },
            {
                "cmd": "add_node",
                "name": "Layers",
                "kind": "blending_effect",
                "params": {
                    "layers": [
                        { "name": "Base", "mode": "normal", "opacity": 100.0 },
                        { "name": "Red", "mode": "normal", "opacity": 100.0 },
                        { "name": "Green", "mode": "screen", "opacity": 50.0 }
                    ]
                },
                "as": "layers"
            },
            { "cmd": "connect_by_keys", "from_key": "$base", "from_socket": "image", "to_key": "$layers", "to_socket": "image_a" },
            { "cmd": "connect_by_keys", "from_key": "$l1", "from_socket": "image", "to_key": "$layers", "to_socket": "image_b" },
            { "cmd": "connect_by_keys", "from_key": "$l2", "from_socket": "image", "to_key": "$layers", "to_socket": "layer_2" },
            { "cmd": "connect_by_keys", "from_key": "$m2", "from_socket": "value", "to_key": "$layers", "to_socket": "opacity_2" },
            { "cmd": "reorder_blend_layer", "key": "$layers", "from_index": 2, "to_index": 0 }
        ]))
        .unwrap();
        let blend_res = blend_session.dispatch_batch(blend_cmds).unwrap();
        let CommandResult::ObjectCreated { key: layers_key } = &blend_res[4] else {
            panic!("expected Layers key");
        };
        let layers_id = blend_session.document().object_by_key(layers_key).unwrap();
        let l2_id = blend_session
            .document()
            .object_by_key(match &blend_res[2] {
                CommandResult::ObjectCreated { key } => key,
                _ => panic!(),
            })
            .unwrap();
        assert_eq!(
            blend_session
                .document()
                .connection_to_input(layers_id, SocketKey::IMAGE_A)
                .unwrap()
                .1
                .from_object,
            l2_id
        );
        assert!(
            blend_session
                .document()
                .connection_to_input(layers_id, SocketKey::OPACITY_0)
                .is_some()
        );
        blend_session
            .dispatch_batch(
                serde_json::from_value(serde_json::json!([
                    { "cmd": "remove_blend_layer", "key": layers_key, "index": 0 }
                ]))
                .unwrap(),
            )
            .unwrap();
        assert_eq!(blend_session.document().connection_count(), 2);
    }

    #[test]
    fn fs_policy_blocks_disabled_and_directory_escapes() {
        let dir = std::env::temp_dir().join(format!("duckx_fs_policy_{}", std::process::id()));
        let inside = dir.join("inside");
        let outside = dir.join("outside");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let png_bytes = [
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let in_file = inside.join("ok.png");
        let out_file = outside.join("nope.png");
        std::fs::write(&in_file, png_bytes).unwrap();
        std::fs::write(&out_file, png_bytes).unwrap();

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let cmd_in = Command::AddImage {
            name: "In".to_string(),
            file_path: Some(in_file.display().to_string()),
            bytes_base64: None,
            width: None,
            height: None,
            x: 0.0,
            y: 0.0,
            parent_key: None,
            as_ref: None,
        };
        assert!(
            session
                .dispatch_command_with_policy(cmd_in.clone(), &FsPolicy::Disabled)
                .unwrap_err()
                .contains("filesystem access disabled")
        );

        let allow = FsPolicy::AllowDir(inside.clone());
        assert!(session.dispatch_command_with_policy(cmd_in, &allow).is_ok());
        assert!(
            allow
                .check_write(&inside.join("sub").join("out.duckx"))
                .is_ok()
        );
        assert!(
            allow
                .check_write(&inside.join("..").join("outside").join("evil.duckx"))
                .is_err()
        );

        let cmd_out = Command::AddImage {
            name: "Out".to_string(),
            file_path: Some(out_file.display().to_string()),
            bytes_base64: None,
            width: None,
            height: None,
            x: 0.0,
            y: 0.0,
            parent_key: None,
            as_ref: None,
        };
        assert!(
            session
                .dispatch_command_with_policy(cmd_out, &allow)
                .unwrap_err()
                .contains("escapes allowed directory")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn place_relative_and_stack_layout_position_cleanly() {
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_frame", "name": "Card", "x": 50.0, "y": 40.0, "width": 120.0, "height": 80.0, "as": "card" },
            { "cmd": "add_rect", "name": "A", "x": 200.0, "y": 200.0, "width": 100.0, "height": 40.0, "stroke_width": 0.0, "parent_key": "$card", "as": "a" },
            { "cmd": "add_rect", "name": "B", "x": 300.0, "y": 300.0, "width": 160.0, "height": 30.0, "stroke_width": 0.0, "parent_key": "$card", "as": "b" },
            { "cmd": "stack_layout", "keys": ["$a", "$b"], "direction": "column", "gap": 12.0, "padding": 16.0, "align": "start", "frame_key": "$card", "fit_frame": true },
            { "cmd": "add_rect", "name": "Badge", "x": 0.0, "y": 0.0, "width": 40.0, "height": 20.0, "stroke_width": 0.0, "as": "badge" },
            { "cmd": "place_relative", "key": "$badge", "anchor_key": "$card", "relation": "right_of", "gap": 24.0, "align": "center" }
        ]))
        .unwrap();

        let results = session.dispatch_batch(batch).unwrap();
        let CommandResult::ObjectCreated { key: card_key } = &results[0] else {
            panic!("card");
        };
        let CommandResult::ObjectCreated { key: a_key } = &results[1] else {
            panic!("a");
        };
        let CommandResult::ObjectCreated { key: b_key } = &results[2] else {
            panic!("b");
        };
        let CommandResult::ObjectCreated { key: badge_key } = &results[4] else {
            panic!("badge");
        };

        let doc = session.document();
        let card_bb = doc
            .world_aabb(doc.object_by_key(card_key).unwrap())
            .unwrap();
        let a_bb = doc.world_aabb(doc.object_by_key(a_key).unwrap()).unwrap();
        let b_bb = doc.world_aabb(doc.object_by_key(b_key).unwrap()).unwrap();
        let badge_bb = doc
            .world_aabb(doc.object_by_key(badge_key).unwrap())
            .unwrap();

        // Card top-left stays pinned around (50, 40) ignoring default frame stroke_width=2.0 (+-1px)
        assert!((a_bb.min.x - (card_bb.min.x + 16.0)).abs() < 1.5);
        assert!((a_bb.min.y - (card_bb.min.y + 16.0)).abs() < 1.5);
        assert!((b_bb.min.y - (a_bb.max.y + 12.0)).abs() < 0.5);
        assert!((badge_bb.min.x - (card_bb.max.x + 24.0)).abs() < 1.5);

        let lint = crate::lint_document(doc, &crate::LintOptions::default());
        assert!(lint.findings.is_empty(), "{:?}", lint.findings);
    }

    #[test]
    fn path_point_commands_align_distribute_and_merge() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "add_object",
                "name": "OpenPath",
                "kind": "path",
                "data": {
                    "subpaths": [{
                        "points": [
                            { "anchor": [0.0, 0.0] },
                            { "anchor": [40.0, 30.0] },
                            { "anchor": [100.0, 60.0] },
                            { "anchor": [12.0, 80.0] }
                        ],
                        "closed": false
                    }]
                },
                "as": "p"
            },
            {
                "cmd": "align_path_points",
                "key": "$p",
                "points": [
                    { "contour": 0, "anchor": 0 },
                    { "contour": 0, "anchor": 1 },
                    { "contour": 0, "anchor": 2 }
                ],
                "kind": "top"
            },
            {
                "cmd": "distribute_path_points",
                "key": "$p",
                "points": [
                    { "contour": 0, "anchor": 0 },
                    { "contour": 0, "anchor": 1 },
                    { "contour": 0, "anchor": 2 }
                ],
                "kind": "horizontal"
            },
            {
                "cmd": "merge_path_points",
                "key": "$p",
                "points": [
                    { "contour": 0, "anchor": 0 },
                    { "contour": 0, "anchor": 3 }
                ]
            }
        ]))
        .unwrap();

        let results = session.dispatch_batch(batch).unwrap();
        let CommandResult::ObjectCreated { key } = &results[0] else {
            panic!("expected path");
        };
        assert_eq!(results[1], CommandResult::Ok);
        assert_eq!(results[2], CommandResult::Ok);
        assert_eq!(results[3], CommandResult::Affected { count: 1 });

        let id = session.document().object_by_key(key).unwrap();
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected path payload");
        };
        assert!(path.primary_closed());
        assert_eq!(path.primary_points().len(), 3);

        let key_batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "align_path_points",
                "key": key,
                "points": [
                    { "contour": 0, "anchor": 0 },
                    { "contour": 0, "anchor": 1 },
                    { "contour": 0, "anchor": 2 }
                ],
                "kind": "center_h",
                "key_point": { "contour": 0, "anchor": 1 }
            }
        ]))
        .unwrap();
        let key_res = session.dispatch_batch(key_batch).unwrap();
        assert_eq!(key_res, vec![CommandResult::Ok]);
        let obj = session.document().object(id).unwrap();
        let Payload::Path(aligned) = session.document().object_payload(id).unwrap() else {
            panic!("expected path payload");
        };
        let pts_world: Vec<Vec2> = (0..3)
            .map(|i| {
                obj.transform()
                    .map_point(aligned.primary_points()[i].anchor, aligned.size())
            })
            .collect();
        assert!((pts_world[0].x - pts_world[1].x).abs() < 1e-3);
        assert!((pts_world[2].x - pts_world[1].x).abs() < 1e-3);
    }

    #[test]
    fn noise_command_fills_defaults_patches_one_field_and_binds_an_alias() {
        use crate::{NoiseFractal, NoiseKind, NoiseParams, NodeKind};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "add_node",
                "name": "Grain",
                "kind": "noise",
                "params": { "octaves": 7, "kind": "simplex" },
                "as": "grain"
            },
            {
                "cmd": "patch_object",
                "key": "$grain",
                "patch": { "params": { "seed": 42 } }
            },
            {
                "cmd": "add_node",
                "name": "SeedSrc",
                "kind": "value",
                "params": { "value": 3.0 },
                "as": "seed_src"
            },
            {
                "cmd": "connect_by_keys",
                "from_key": "$seed_src",
                "from_socket": "value",
                "to_key": "$grain",
                "to_socket": "seed"
            }
        ]))
        .unwrap();
        let results = session.dispatch_batch(batch).unwrap();
        let CommandResult::ObjectCreated { key } = &results[0] else {
            panic!("expected created noise, got {:?}", results[0]);
        };
        let id = session.document().object_by_key(key).unwrap();
        let Payload::Node(node) = session.document().object_payload(id).unwrap() else {
            panic!("expected a node");
        };
        let NodeParams::Noise(params) = &node.params else {
            panic!("expected noise params");
        };
        assert_eq!(node.kind(), NodeKind::Noise);
        assert_eq!(params.octaves, 7);
        assert_eq!(params.kind, NoiseKind::Simplex);
        assert_eq!(params.fractal, NoiseFractal::Fbm);
        assert_eq!(params.seed, 42);
        assert_eq!(params.scale, NoiseParams::default().scale);
        assert_eq!(params.width, 512);
        assert_eq!(params.height, 512);
        assert_eq!(params.color_a, [0, 0, 0, 255]);
        assert_eq!(params.color_b, [255, 255, 255, 255]);
        assert!(!params.tileable);
        assert_eq!(session.document().connections_to(id).len(), 1);

        let bad: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "add_node",
                "name": "Bad",
                "kind": "noise",
                "params": { "kind": "not-a-noise" }
            }
        ]))
        .unwrap();
        let err = session.dispatch_batch(bad).unwrap_err();
        assert!(
            err.contains("unknown noise kind"),
            "expected a clear enum error, got {err}"
        );
    }

    #[test]
    fn noise_command_accepts_white_gaussian_film_grain_and_rgb() {
        use crate::{NoiseColorMode, NoiseKind};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "add_node",
                "name": "White RGB",
                "kind": "noise",
                "params": { "kind": "white", "color_mode": "rgb", "fractal": "single", "octaves": 1, "scale": 512.0 }
            },
            {
                "cmd": "add_node",
                "name": "Mono Gaussian",
                "kind": "noise",
                "params": { "kind": "gaussian", "color_mode": "grayscale", "fractal": "single", "octaves": 1, "scale": 512.0 }
            },
            {
                "cmd": "add_node",
                "name": "Film Grain",
                "kind": "noise",
                "params": { "kind": "film_grain", "color_mode": "grayscale", "fractal": "fbm", "octaves": 3, "scale": 256.0 }
            }
        ]))
        .unwrap();
        let results = session.dispatch_batch(batch).unwrap();
        let expected = [
            (NoiseKind::White, NoiseColorMode::Rgb),
            (NoiseKind::Gaussian, NoiseColorMode::Grayscale),
            (NoiseKind::FilmGrain, NoiseColorMode::Grayscale),
        ];
        for (res, (exp_kind, exp_color)) in results.into_iter().zip(expected) {
            let CommandResult::ObjectCreated { key } = res else {
                panic!("expected ObjectCreated");
            };
            let id = session.document().object_by_key(&key).unwrap();
            let Payload::Node(node) = session.document().object_payload(id).unwrap() else {
                panic!("expected node");
            };
            let NodeParams::Noise(params) = node.params else {
                panic!("expected noise params");
            };
            assert_eq!(params.kind, exp_kind);
            assert_eq!(params.color_mode, exp_color);
        }
    }

    #[test]
    fn tile_command_fills_defaults_patches_fields_and_rejects_bad_mode() {
        use crate::{NodeKind, TileSizeMode};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "add_node",
                "name": "Grid",
                "kind": "tile",
                "params": { "columns": 5, "rows": 5, "mirror_x": true },
                "as": "tile"
            },
            {
                "cmd": "patch_object",
                "key": "$tile",
                "patch": { "params": { "size_mode": "keep_size", "offset_x": 0.5 } }
            }
        ]))
        .unwrap();
        let results = session.dispatch_batch(batch).unwrap();
        let CommandResult::ObjectCreated { key } = &results[0] else {
            panic!("expected created tile, got {:?}", results[0]);
        };
        let id = session.document().object_by_key(key).unwrap();
        let Payload::Node(node) = session.document().object_payload(id).unwrap() else {
            panic!("expected a node");
        };
        assert_eq!(node.kind(), NodeKind::Tile);
        assert_eq!(
            node.params,
            NodeParams::Tile {
                size_mode: TileSizeMode::KeepSize,
                columns: 5,
                rows: 5,
                mirror_x: true,
                mirror_y: false,
                offset_x: 0.5,
                offset_y: 0.0,
            }
        );

        let bad: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "add_node",
                "name": "BadTile",
                "kind": "tile",
                "params": { "size_mode": "bogus" }
            }
        ]))
        .unwrap();
        let err = session.dispatch_batch(bad).unwrap_err();
        assert!(err.contains("unknown tile size mode"), "got {err}");
    }

    #[test]
    fn flow_commands_build_an_inspectable_relationship_graph() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_text", "name": "Login", "text": "Login", "x": 0, "y": 0, "as": "login" },
            { "cmd": "add_rect", "name": "Screenshot", "x": 400, "y": 0, "width": 200, "height": 120, "as": "shot" },
            {
                "cmd": "add_flow",
                "from": { "key": "$login", "anchor": "e" },
                "to": { "key": "$shot", "anchor": { "free": [0.0, 0.5] }, "pointer": { "u": 0.32, "v": 0.61, "note": "Submit button" } },
                "label": "calls",
                "style": { "stroke_width": 3, "stroke_dashed": true },
                "as": "f"
            },
            { "cmd": "add_flow", "from": { "key": "$login" }, "to": { "point": [100, 400] }, "direction": "both", "as": "loose" }
        ]))
        .unwrap();
        let results = session.dispatch_batch(batch).unwrap();
        let CommandResult::ObjectCreated { key: flow_key } = &results[2] else {
            panic!("expected flow key");
        };

        let flows = crate::schema::inspect_flows(session.document());
        assert_eq!(flows.len(), 2);
        assert_eq!(flows[0].label.as_deref(), Some("calls"));
        assert_eq!(flows[0].direction, "forward");
        assert_eq!(flows[1].direction, "both");
        let text = crate::schema::flows_text(&flows);
        assert!(text.contains("\"calls\""), "{text}");
        assert!(text.contains(".E -->"), "{text}");
        assert!(text.contains("<->"), "{text}");
        assert!(text.contains("@(0.32,0.61) \"Submit button\""), "{text}");
        assert!(text.contains("(100,400)"), "{text}");

        let lint =
            crate::lint::lint_document(session.document(), &crate::lint::LintOptions::default());
        let codes: Vec<_> = lint.findings.iter().map(|f| f.code).collect();
        assert!(
            codes.contains(&crate::lint::LintCode::FlowDetached),
            "{codes:?}"
        );

        let shot = session.document().object_by_key(&{
            let CommandResult::ObjectCreated { key } = &results[1] else {
                panic!("expected rect key");
            };
            key.clone()
        });
        let retarget: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "set_flow_end", "key": flows[1].key, "end": "to", "spec": { "key": session.document().object(shot.unwrap()).unwrap().key(), "pointer": { "u": 0.5, "v": 0.5 } } }
        ]))
        .unwrap();
        session.dispatch_batch(retarget).unwrap();
        let lint =
            crate::lint::lint_document(session.document(), &crate::lint::LintOptions::default());
        let codes: Vec<_> = lint.findings.iter().map(|f| f.code).collect();
        assert!(
            !codes.contains(&crate::lint::LintCode::FlowDetached),
            "{codes:?}"
        );
        assert!(
            codes.contains(&crate::lint::LintCode::FlowPointerUnlabeled),
            "{codes:?}"
        );

        let bad: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "set_flow_end", "key": flow_key, "end": "to", "spec": { "key": flow_key } }
        ]))
        .unwrap();
        assert!(session.dispatch_batch(bad).is_err());
    }

    #[test]
    fn duplicate_nodes_with_wires_command_preserves_internal_and_external_wires() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_node", "name": "Src", "kind": "color", "x": 0.0, "y": 0.0, "as": "src" },
            { "cmd": "add_node", "name": "Inv", "kind": "invert", "x": 200.0, "y": 0.0, "as": "inv" },
            { "cmd": "add_node", "name": "Out", "kind": "image_output", "x": 400.0, "y": 0.0, "as": "out" },
            { "cmd": "connect_by_keys", "from_key": "$src", "from_socket": "image", "to_key": "$inv", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$inv", "from_socket": "image", "to_key": "$out", "to_socket": "image" },
            { "cmd": "duplicate_nodes_with_wires", "keys": ["$inv", "$out"], "offset_x": 0.0, "offset_y": 200.0, "as": "dup" }
        ]))
        .unwrap();
        let results = session.dispatch_batch(batch).expect("batch should succeed");
        let CommandResult::ObjectsCreated { keys } = &results[5] else {
            panic!("expected ObjectsCreated");
        };
        assert_eq!(keys.len(), 2);
        let c_inv = session.document().object_by_key(&keys[0]).unwrap();
        let c_out = session.document().object_by_key(&keys[1]).unwrap();
        assert_eq!(session.document().object_count(), 5);
        assert_eq!(session.document().connection_count(), 4);
        assert!(
            session
                .document()
                .connections_to(c_inv)
                .iter()
                .any(|(_, c)| c.from_object != c_inv)
        );
        assert!(
            session
                .document()
                .connections_from(c_inv)
                .iter()
                .any(|(_, c)| c.to_object == c_out)
        );
    }

    #[test]
    fn path_point_commands_round_trip_via_json_and_aliases() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_rect", "name": "R", "width": 100.0, "height": 100.0, "as": "rect" },
            {
                "cmd": "transform_path_points",
                "key": "$rect",
                "points": [{ "contour": 0, "anchor": 0 }, { "contour": 0, "anchor": 1 }],
                "scale": [2.0, 1.0]
            },
            {
                "cmd": "paste_path_subpaths",
                "key": "$rect",
                "subpaths": [{
                    "points": [
                        { "anchor": [10.0, 10.0] },
                        { "anchor": [30.0, 20.0] }
                    ],
                    "closed": false
                }]
            },
            {
                "cmd": "delete_path_points",
                "key": "$rect",
                "points": [{ "contour": 0, "anchor": 0 }, { "contour": 0, "anchor": 1 }]
            }
        ]))
        .expect("parse batch");

        let results = session.dispatch_batch(batch).expect("exec batch");
        assert_eq!(results.len(), 4);
        let CommandResult::ObjectCreated { key } = &results[0] else {
            panic!("expected ObjectCreated");
        };
        assert!(matches!(results[1], CommandResult::Ok));
        assert!(matches!(results[2], CommandResult::Affected { count: 2 }));
        assert!(matches!(results[3], CommandResult::Ok));
        let id = session.document().object_by_key(key).expect("rect id");
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(path.contour_count(), 2);
        assert!(!path.contour_closed(0));
        assert_eq!(path.contour_points(0).len(), 2);
    }

    #[test]
    fn gradient_paint_commands_and_patch_round_trip() {
        let mut session = Session::new(Vec2::new(600.0, 400.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "add_rect",
                "name": "GradRect",
                "width": 120.0,
                "height": 80.0,
                "fill": {
                    "kind": "linear",
                    "start": [0.0, 0.5],
                    "end": [1.0, 0.5],
                    "spread": "reflect",
                    "stops": [
                        { "offset": 0.0, "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 } },
                        { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 } }
                    ]
                },
                "stroke": { "r": 0.1, "g": 0.1, "b": 0.1, "a": 1.0 },
                "stroke_width": 2.0,
                "as": "rect"
            },
            {
                "cmd": "add_ellipse",
                "name": "GradEllipse",
                "width": 100.0,
                "height": 100.0,
                "fill": {
                    "kind": "radial",
                    "center": [0.5, 0.5],
                    "radius": 0.5,
                    "stops": [
                        { "offset": 0.0, "color": { "r": 1.0, "g": 1.0, "b": 0.0, "a": 1.0 } },
                        { "offset": 1.0, "color": { "r": 0.0, "g": 0.5, "b": 1.0, "a": 1.0 } }
                    ]
                },
                "stroke": {
                    "kind": "linear",
                    "start": [0.0, 0.0],
                    "end": [1.0, 1.0],
                    "stops": [
                        { "offset": 0.0, "color": { "r": 0.0, "g": 1.0, "b": 0.0, "a": 1.0 } },
                        { "offset": 1.0, "color": { "r": 1.0, "g": 0.0, "b": 1.0, "a": 1.0 } }
                    ]
                },
                "as": "ellipse"
            },
            {
                "cmd": "add_polygon",
                "name": "GradPoly",
                "sides": 6,
                "width": 90.0,
                "height": 90.0,
                "fill": { "r": 0.2, "g": 0.4, "b": 0.8, "a": 1.0 },
                "as": "poly"
            },
            {
                "cmd": "patch_object",
                "key": "$poly",
                "patch": {
                    "fill": {
                        "kind": "linear",
                        "start": [0.0, 0.0],
                        "end": [1.0, 0.0],
                        "stops": [
                            { "offset": 0.0, "color": { "r": 0.9, "g": 0.1, "b": 0.1, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.1, "g": 0.9, "b": 0.1, "a": 1.0 } }
                        ]
                    }
                }
            },
            {
                "cmd": "patch_object",
                "key": "$poly",
                "patch": {
                    "fill": {
                        "kind": "radial",
                        "center": [0.4, 0.4],
                        "radius": 0.6,
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 } }
                        ]
                    }
                }
            },
            {
                "cmd": "patch_object",
                "key": "$poly",
                "patch": {
                    "fill": { "r": 0.5, "g": 0.5, "b": 0.5, "a": 1.0 }
                }
            }
        ]))
        .expect("parse gradient batch");

        let results = session.dispatch_batch(batch).expect("exec gradient batch");
        assert_eq!(results.len(), 6);

        let CommandResult::ObjectCreated { key: rect_key } = &results[0] else {
            panic!("expected ObjectCreated for rect");
        };
        let CommandResult::ObjectCreated { key: ellipse_key } = &results[1] else {
            panic!("expected ObjectCreated for ellipse");
        };
        let CommandResult::ObjectCreated { key: poly_key } = &results[2] else {
            panic!("expected ObjectCreated for poly");
        };

        let rect_id = session.document().object_by_key(rect_key).unwrap();
        let Payload::Path(rect) = session.document().object_payload(rect_id).unwrap() else {
            panic!("expected path");
        };
        assert!(matches!(rect.fill, Some(Paint::Linear(_))));
        assert!(matches!(rect.stroke, Paint::Solid(_)));

        let ellipse_id = session.document().object_by_key(ellipse_key).unwrap();
        let Payload::Path(ellipse) = session.document().object_payload(ellipse_id).unwrap() else {
            panic!("expected path");
        };
        assert!(matches!(ellipse.fill, Some(Paint::Radial(_))));
        assert!(matches!(ellipse.stroke, Paint::Linear(_)));

        let poly_id = session.document().object_by_key(poly_key).unwrap();
        let Payload::Path(poly) = session.document().object_payload(poly_id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(poly.fill, Some(Paint::Solid(Rgba::new(0.5, 0.5, 0.5, 1.0))));
    }

    #[test]
    fn prompt_attachments_resolve_aliases_and_enforce_fs_policy() {
        let tmp = std::env::temp_dir().join(format!(
            "duckx_prompt_att_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let ref_file = tmp.join("note.txt");
        std::fs::write(&ref_file, "hello").unwrap();

        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_rect", "name": "Card", "width": 100.0, "height": 60.0, "as": "card" },
            {
                "cmd": "add_node",
                "name": "Prompt",
                "kind": "prompt",
                "params": {
                    "text": "Review this",
                    "attachments": [
                        { "kind": "canvas_object", "key": "$card" },
                        { "kind": "canvas_object", "key": "$card" },
                        { "kind": "file", "path": ref_file.to_string_lossy() }
                    ]
                },
                "as": "prompt"
            }
        ]))
        .unwrap();

        // FsPolicy::Disabled rejects file attachments.
        assert!(
            session
                .dispatch_batch_with_policy(batch.clone(), &FsPolicy::Disabled)
                .is_err()
        );

        // AllowDir permits files inside the directory and resolves $card alias + deduplicates.
        let out = session
            .dispatch_batch_with_policy(batch, &FsPolicy::AllowDir(tmp.clone()))
            .unwrap();
        let CommandResult::ObjectCreated { key: card_key } = out[0].clone() else {
            panic!("expected ObjectCreated for card");
        };
        let CommandResult::ObjectCreated { key: prompt_key } = out[1].clone() else {
            panic!("expected ObjectCreated for prompt");
        };
        let prompt_id = session.document().object_by_key(&prompt_key).unwrap();
        let Some(Payload::Node(node)) = session.document().object_payload(prompt_id) else {
            panic!("expected prompt node");
        };
        match &node.params {
            NodeParams::Prompt { text, attachments } => {
                assert_eq!(text, "Review this");
                assert_eq!(attachments.len(), 2);
                assert_eq!(
                    attachments[0],
                    crate::PromptAttachment::CanvasObject { key: card_key }
                );
                assert_eq!(
                    attachments[1],
                    crate::PromptAttachment::File {
                        path: ref_file.to_string_lossy().to_string()
                    }
                );
            }
            other => panic!("expected Prompt params, got {other:?}"),
        }

        // Legacy V2AiParams JSON with prompt and file_path still deserializes cleanly,
        // and re-serializing omits them.
        let legacy_ai = crate::node_from_json(serde_json::json!({
            "kind": "ai",
            "params": {
                "prompt": "old inline prompt",
                "file_path": "C:\\old.png",
                "output_mode": "text"
            }
        }))
        .unwrap();
        let (_kind, encoded) = crate::payload_to_json(&Payload::Node(legacy_ai));
        assert!(encoded["params"].get("prompt").is_none());
        assert!(encoded["params"].get("file_path").is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn add_path_svg_d_normalizes_origin_and_supports_named_group() {
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            {
                "cmd": "add_path",
                "name": "CurveShape",
                "d": "M 100 200 C 120 180 160 180 180 200 L 180 240 L 100 240 Z",
                "x": 50.0,
                "y": 60.0,
                "fill_rule": "nonzero",
                "fill": { "r": 1.0, "g": 0.4, "b": 0.2, "a": 1.0 },
                "as": "p1"
            },
            {
                "cmd": "add_object",
                "name": "OffsetPath",
                "kind": "path",
                "x": 50.0,
                "y": 60.0,
                "data": {
                    "subpaths": [{
                        "closed": true,
                        "points": [
                            { "anchor": [100.0, 200.0] },
                            { "anchor": [140.0, 200.0] },
                            { "anchor": [140.0, 220.0] },
                            { "anchor": [100.0, 220.0] }
                        ]
                    }]
                },
                "as": "p2"
            },
            {
                "cmd": "group_by_keys",
                "name": "Dino Mascot",
                "keys": ["$p1", "$p2"],
                "as": "grp"
            }
        ]))
        .expect("parse batch");

        let results = session
            .dispatch_batch_atomic(batch, Some("test".to_string()))
            .expect("exec batch");
        assert_eq!(results.len(), 3);

        let CommandResult::ObjectCreated { key: p1_key } = &results[0] else {
            panic!("expected ObjectCreated for p1");
        };
        let CommandResult::ObjectCreated { key: p2_key } = &results[1] else {
            panic!("expected ObjectCreated for p2");
        };
        let CommandResult::ObjectCreated { key: grp_key } = &results[2] else {
            panic!("expected ObjectCreated for grp");
        };

        let p1_id = session.document().object_by_key(p1_key).unwrap();
        let Payload::Path(p1) = session.document().object_payload(p1_id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(p1.geometry.fill_rule, FillRule::NonZero);
        let p1_local = p1.bounds();
        assert!(p1_local.min.x.abs() < 1e-3 && p1_local.min.y.abs() < 1e-3);
        let p1_world = session.document().world_aabb(p1_id).unwrap();
        assert!(
            (p1_world.min.x - 150.0).abs() < 1e-2,
            "p1_world.min.x={}",
            p1_world.min.x
        );
        assert!(
            p1_world.min.y >= 240.0 && p1_world.min.y < 260.0,
            "p1_world={p1_world:?} p1_local={p1_local:?}"
        );

        let p2_id = session.document().object_by_key(p2_key).unwrap();
        let Payload::Path(p2) = session.document().object_payload(p2_id).unwrap() else {
            panic!("expected path");
        };
        let p2_local = p2.bounds();
        assert!(p2_local.min.x.abs() < 1e-3 && p2_local.min.y.abs() < 1e-3);
        let p2_world = session.document().world_aabb(p2_id).unwrap();
        assert!((p2_world.min.x - 150.0).abs() < 1e-2);
        assert!((p2_world.min.y - 260.0).abs() < 1e-2);
        assert!((p2_world.width() - 40.0).abs() < 1e-2);
        assert!((p2_world.height() - 20.0).abs() < 1e-2);

        let grp_id = session.document().object_by_key(grp_key).unwrap();
        assert_eq!(session.document().object(grp_id).unwrap().name(), "Dino Mascot");

        // Omitting `name` still defaults to "Group".
        let default_grp: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_rect", "name": "A", "width": 10.0, "height": 10.0, "as": "a" },
            { "cmd": "add_rect", "name": "B", "width": 10.0, "height": 10.0, "as": "b" },
            { "cmd": "group_by_keys", "keys": ["$a", "$b"], "as": "g" }
        ]))
        .unwrap();
        let def_res = session.dispatch_batch(default_grp).unwrap();
        let CommandResult::ObjectCreated { key: def_key } = &def_res[2] else {
            panic!("expected ObjectCreated for default group");
        };
        let def_id = session.document().object_by_key(def_key).unwrap();
        assert_eq!(session.document().object(def_id).unwrap().name(), "Group");
    }

    #[test]
    fn batch_commands_resolve_ref_selectors_and_return_aliases() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let setup: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_rect", "name": "Body", "width": 40.0, "height": 40.0, "as": "body" },
            { "cmd": "add_rect", "name": "Eye", "width": 10.0, "height": 10.0, "as": "eye" },
            { "cmd": "group_by_keys", "name": "Mascot", "keys": ["$body", "$eye"], "as": "mascot" }
        ]))
        .unwrap();
        let (results, aliases) = session
            .dispatch_batch_atomic_with_policy_and_aliases(
                setup,
                Some("setup".to_string()),
                &FsPolicy::Unrestricted,
            )
            .unwrap();
        let CommandResult::ObjectCreated { key: body_key } = &results[0] else {
            panic!("expected body key");
        };
        assert_eq!(aliases.get("body"), Some(&vec![body_key.clone()]));
        let aliases_json = batch_aliases_to_json(&aliases);
        assert_eq!(aliases_json.get("body").and_then(|v| v.as_str()), Some(body_key.as_str()));

        // Resolve via `Group/Child`, unique `Name`, and `Name#key`.
        let patch_by_ref: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "patch_object", "key": "Mascot/Body", "patch": { "fill": "#ff0000" } },
            { "cmd": "move_by_key", "key": "Eye", "x": 12.0, "y": 14.0 },
            { "cmd": "rename_by_key", "key": format!("Body#{body_key}"), "name": "BodyRenamed" }
        ]))
        .unwrap();
        session.dispatch_batch(patch_by_ref).unwrap();

        let body_id = session.document().object_by_key(body_key).unwrap();
        assert_eq!(session.document().object(body_id).unwrap().name(), "BodyRenamed");
        let Payload::Path(body_path) = session.document().object_payload(body_id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(
            body_path.fill,
            Some(Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)))
        );

        // Duplicate root names must error as ambiguous instead of picking arbitrarily.
        let dup: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_rect", "name": "Dup", "width": 8.0, "height": 8.0 },
            { "cmd": "add_rect", "name": "Dup", "width": 8.0, "height": 8.0 },
            { "cmd": "move_by_key", "key": "Dup", "x": 50.0, "y": 50.0 }
        ]))
        .unwrap();
        let err = session.dispatch_batch(dup).unwrap_err();
        assert!(err.contains("ambiguous"), "expected ambiguous error, got: {err}");
        assert!(
            err.starts_with("command[2] (move_by_key):"),
            "expected indexed command prefix, got: {err}"
        );
    }

    #[test]
    fn named_clip_group_uses_mask_bounds_and_empty_key_error_is_explicit() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let setup: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_rect", "name": "BigContent", "x": 0.0, "y": 0.0, "width": 200.0, "height": 180.0, "as": "big" },
            { "cmd": "add_rect", "name": "Mask", "x": 20.0, "y": 30.0, "width": 60.0, "height": 50.0, "as": "mask" },
            { "cmd": "make_clipping_mask", "name": "MaskedBody", "keys": ["$big", "$mask"], "as": "clip" }
        ]))
        .unwrap();
        let results = session.dispatch_batch(setup).unwrap();
        let CommandResult::ObjectCreated { key: clip_key } = &results[2] else {
            panic!("expected clip group key");
        };
        let clip_id = session.document().object_by_key(clip_key).unwrap();
        assert_eq!(session.document().object(clip_id).unwrap().name(), "MaskedBody");
        let aabb = group_tight_aabb(session.document(), clip_id).unwrap();
        assert!((aabb.min.x - 20.0).abs() < 0.01);
        assert!((aabb.min.y - 30.0).abs() < 0.01);
        assert!((aabb.max.x - 80.0).abs() < 0.01);
        assert!((aabb.max.y - 80.0).abs() < 0.01);

        let bad: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "move_by_key", "key": "", "x": 10.0, "y": 10.0 }
        ]))
        .unwrap();
        let err = session.dispatch_batch(bad).unwrap_err();
        assert!(
            err.starts_with("command[0] (move_by_key):") && err.contains("empty object key"),
            "expected explicit empty key error, got: {err}"
        );
    }

    #[test]
    fn copy_cut_paste_round_trip_with_aliases_undo_and_policy() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_rect", "name": "BoxA", "x": 100.0, "y": 50.0, "width": 80.0, "height": 40.0, "as": "a" },
            { "cmd": "copy_by_keys", "keys": ["$a"] },
            { "cmd": "paste", "offset_x": 10.0, "offset_y": 20.0, "as": "copy1" },
            { "cmd": "paste", "in_place": true, "as": "copy2" }
        ]))
        .unwrap();
        let results = session.dispatch_batch(batch).unwrap();
        assert_eq!(results[1], CommandResult::Affected { count: 1 });
        let CommandResult::ObjectsCreated { keys: copy1_keys } = &results[2] else {
            panic!("expected created keys for paste 1");
        };
        let CommandResult::ObjectsCreated { keys: copy2_keys } = &results[3] else {
            panic!("expected created keys for paste 2");
        };
        let copy1_id = session.document().object_by_key(&copy1_keys[0]).unwrap();
        let copy2_id = session.document().object_by_key(&copy2_keys[0]).unwrap();
        let b1 = session.document().world_aabb(copy1_id).unwrap();
        let b2 = session.document().world_aabb(copy2_id).unwrap();
        assert!((b1.min.x - 110.0).abs() < 0.01);
        assert!((b1.min.y - 70.0).abs() < 0.01);
        assert!((b2.min.x - 100.0).abs() < 0.01);
        assert!((b2.min.y - 50.0).abs() < 0.01);

        // Cut removes original and saves to clipboard; paste restores; undo restores original.
        let cut_batch: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "cut_by_keys", "keys": [copy1_keys[0].clone()] },
            { "cmd": "paste", "x": 300.0, "y": 200.0, "as": "restored" }
        ]))
        .unwrap();
        let cut_res = session.dispatch_batch(cut_batch).unwrap();
        assert_eq!(cut_res[0], CommandResult::Affected { count: 1 });
        assert!(session.document().object_by_key(&copy1_keys[0]).is_none());
        let CommandResult::ObjectsCreated { keys: restored_keys } = &cut_res[1] else {
            panic!("expected created keys for restored paste");
        };
        assert!(session.document().object_by_key(&restored_keys[0]).is_some());
        assert!(session.undo()); // undoes paste
        assert!(session.undo()); // undoes cut delete
        assert!(session.document().object_by_key(&copy1_keys[0]).is_some());

        // File round-trip & FsPolicy::Disabled check
        let dir = std::env::temp_dir().join(format!(
            "duckx_cmd_clip_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let clip_path = dir.join("item.duckxclip");
        let disabled_err = session
            .dispatch_command_with_policy(
                Command::CopyByKeys {
                    keys: vec![copy2_keys[0].clone()],
                    out_path: Some(clip_path.display().to_string()),
                },
                &FsPolicy::Disabled,
            )
            .unwrap_err();
        assert!(disabled_err.contains("disabled"), "{disabled_err}");

        session
            .dispatch_command_with_policy(
                Command::CopyByKeys {
                    keys: vec![copy2_keys[0].clone()],
                    out_path: Some(clip_path.display().to_string()),
                },
                &FsPolicy::Unrestricted,
            )
            .unwrap();
        let pkg_bytes = std::fs::read(&clip_path).unwrap();
        let b64 = crate::encode_base64(&pkg_bytes);
        let mut dst = Session::new(Vec2::new(800.0, 600.0));
        dst.dispatch_command_with_policy(
            Command::Paste {
                x: Some(50.0),
                y: Some(60.0),
                offset_x: None,
                offset_y: None,
                in_place: false,
                from_path: Some(clip_path.display().to_string()),
                bundle_base64: None,
                as_ref: None,
            },
            &FsPolicy::Unrestricted,
        )
        .unwrap();
        assert_eq!(dst.document().object_count(), 1);
        dst.dispatch_command_with_policy(
            Command::Paste {
                x: None,
                y: None,
                offset_x: Some(10.0),
                offset_y: Some(10.0),
                in_place: false,
                from_path: None,
                bundle_base64: Some(b64),
                as_ref: None,
            },
            &FsPolicy::Disabled,
        )
        .unwrap();
        assert_eq!(dst.document().object_count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_nodes_command_batch_and_catalog_parity() {
        use crate::{NodeKind, ScalarValue, SocketKey};

        let catalog = crate::schema::node_catalog();
        for kind in [
            NodeKind::Text,
            NodeKind::ToText,
            NodeKind::ParseText,
            NodeKind::JoinText,
            NodeKind::TextTemplate,
            NodeKind::ReplaceText,
            NodeKind::TextTransform,
            NodeKind::SliceSplitText,
            NodeKind::TextInfo,
            NodeKind::TextMatch,
        ] {
            assert!(
                catalog.iter().any(|entry| entry.kind == kind.as_str()),
                "missing node catalog entry for {}",
                kind.as_str()
            );
        }

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let batch = serde_json::json!([
            { "cmd": "add_node", "name": "Src", "kind": "text", "params": { "value": "Hello Duckx!" }, "as": "src" },
            { "cmd": "add_node", "name": "Tpl", "kind": "text_template", "params": { "template": "Tag: {a}" }, "as": "tpl" },
            { "cmd": "add_node", "name": "Slug", "kind": "text_transform", "params": { "op": "slugify" }, "as": "slug" },
            { "cmd": "add_node", "name": "Out", "kind": "output", "as": "out" },
            { "cmd": "connect_by_keys", "from_key": "$src", "from_socket": "text", "to_key": "$tpl", "to_socket": "a" },
            { "cmd": "connect_by_keys", "from_key": "$tpl", "from_socket": "text", "to_key": "$slug", "to_socket": "text" },
            { "cmd": "connect_by_keys", "from_key": "$slug", "from_socket": "text", "to_key": "$out", "to_socket": "input" }
        ]);
        let cmds: Vec<Command> = serde_json::from_value(batch).unwrap();
        let results = session.dispatch_batch(cmds).unwrap();
        let CommandResult::ObjectCreated { key: out_key, .. } = &results[3] else {
            panic!("expected ObjectCreated for Out");
        };
        let out_id = session.document().object_by_key(out_key).unwrap();
        assert_eq!(
            session
                .document()
                .eval_lightweight_output(out_id, SocketKey::INPUT),
            Some(ScalarValue::Text("tag-hello-duckx".into()))
        );
    }
}

fn expand_clipboard_ids(doc: &Document, ids: &[ObjectId]) -> Vec<ObjectId> {
    let mut expanded = expand_frame_members(doc, ids);
    let mut cursor = 0;
    while cursor < expanded.len() {
        let id = expanded[cursor];
        if is_node_group(doc, id) {
            for child in doc.children(id) {
                if !expanded.contains(&child) {
                    expanded.push(child);
                }
            }
        }
        cursor += 1;
    }
    expanded
}

fn decode_clipboard_bytes(bytes: &[u8]) -> Result<ClipboardBundle, String> {
    ClipboardBundle::decode_package(bytes).or_else(|pkg_err| {
        std::str::from_utf8(bytes)
            .ok()
            .and_then(|s| ClipboardBundle::decode_json(s).ok())
            .ok_or_else(|| format!("decode clipboard bundle: {pkg_err}"))
    })
}
