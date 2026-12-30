//! Node system runtime state, pull-based background evaluation, debounce/cancellation,
//! `ProcessManager` integration, `get_socket()` wiring, and save-path normalization.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use duckx_core::{
    Aabb, AddObject, CommittedEdit, ConnectSockets, ConnectionId, DisconnectSockets, Document,
    MathOp, ModalKind, NewObject, NodeCategory, NodeKind, NodeParams, NodePayload, ObjectId,
    OpResult, OutputImageFormat, OutputSettings, Payload, RemoveBlendLayer, RemoveCustomChannel,
    ReorderBlendLayer, RewireSocket, SetNode, SocketDir, SocketKey, SocketType, Transform2D, Vec2,
    Viewport, in_edit_scope, is_in_group_subtree, is_node_group, nearest_node_group_parent,
    resolved_blend_layer_name, resolved_custom_channel_name, shown_on_canvas,
};
use duckx_render::{
    DecodedImage, EvalResolution, ExtraChannel, NodeEvalEngine, NodeEvalEvent, NodeEvalSnapshot,
    NodeJobLane, NodeJobPriority, styled_path_from_fill_stroke, text_background_path,
    text_to_vector_local_with_options, vector_paths_to_svg_output,
};
use gpui::{Bounds, Context, Pixels, Point, RenderImage, SharedString, Window, point, px, size};
use gpui_duckx::{
    CanvasPointer, NodeConnectFlow, NodeFlowTargetAction, NodeWireCut, SnackbarKind, SocketDefUi,
    SocketDirectionUi, SocketTypeUi, UI_FONT_FAMILY, WIRE_HIT_TOLERANCE_PX, wire_hit_test,
    wire_intersects_segment,
};

use super::helpers::parse_object_key;
use super::{Drag, Editor, MoveDrag};
use crate::images::{upload_bgra, upload_rgba};
use crate::picker::{PickerOutcome, picker_outcome};
use crate::tasks::{TaskId, TaskKind};

/// True while the primary button is down. Typed commits see `false` and record one command.
fn primary_pointer_held() -> bool {
    #[cfg(windows)]
    {
        super::win_pointer::left_down()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(super) const PROCESS_PROMOTION_MS: u64 = 300;
const PUMP_INTERVAL_MS: u64 = 16;
const FS_PROBE_TTL: Duration = Duration::from_millis(500);
const MAX_CONCURRENT_HYDRATION: usize = 1;
const HYDRATION_VIEWPORT_MARGIN_FRAC: f32 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SinkJobTrigger {
    Interactive,
    Hydration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SinkChangeAction {
    IdleOnOpen,
    ScheduleHydration,
    ScheduleEditDebounce,
    ClearEmpty,
    StayManual,
}

fn classify_sink_change(
    first_seen: bool,
    suppress_initial_eval: bool,
    has_image_input: bool,
    auto_enabled: bool,
) -> SinkChangeAction {
    if !has_image_input {
        SinkChangeAction::ClearEmpty
    } else if !auto_enabled {
        SinkChangeAction::StayManual
    } else if first_seen && suppress_initial_eval {
        SinkChangeAction::IdleOnOpen
    } else if first_seen {
        SinkChangeAction::ScheduleHydration
    } else {
        SinkChangeAction::ScheduleEditDebounce
    }
}

fn padded_hydration_bounds(vp: Aabb) -> Aabb {
    let mx = vp.width().max(0.0) * HYDRATION_VIEWPORT_MARGIN_FRAC;
    let my = vp.height().max(0.0) * HYDRATION_VIEWPORT_MARGIN_FRAC;
    Aabb {
        min: Vec2::new(vp.min.x - mx, vp.min.y - my),
        max: Vec2::new(vp.max.x + mx, vp.max.y + my),
    }
}

fn sink_hydration_distance_sq(
    doc: &Document,
    sink_id: ObjectId,
    targets: &[ObjectId],
    pinned: bool,
    isolated: Option<ObjectId>,
    bounds: Aabb,
    center: Vec2,
) -> Option<f32> {
    if pinned {
        return Some(0.0);
    }
    let mut best: Option<f32> = None;
    for id in std::iter::once(sink_id).chain(targets.iter().copied()) {
        if !endpoint_visible(doc, id, isolated) {
            continue;
        }
        let Some(aabb) = doc.world_aabb(id) else {
            continue;
        };
        if !aabb.intersects(bounds) {
            continue;
        }
        let c = Vec2::new(
            (aabb.min.x + aabb.max.x) * 0.5,
            (aabb.min.y + aabb.max.y) * 0.5,
        );
        let dist_sq = (c.x - center.x).powi(2) + (c.y - center.y).powi(2);
        best = Some(best.map_or(dist_sq, |cur| cur.min(dist_sq)));
    }
    best
}

#[derive(Clone, Debug)]
enum LiveSinkKind {
    Image(OutputSettings),
    Ascii,
}

impl LiveSinkKind {
    fn auto_enabled(&self) -> bool {
        match self {
            Self::Image(s) => s.auto_enabled,
            Self::Ascii => true,
        }
    }

    fn auto_delay_ms(&self) -> u32 {
        match self {
            Self::Image(s) => s.auto_delay_ms,
            Self::Ascii => 30,
        }
    }

    fn is_ascii(&self) -> bool {
        matches!(self, Self::Ascii)
    }
}

fn select_next_hydration_sink(
    doc: &Document,
    live_sinks: &[(ObjectId, LiveSinkKind)],
    sinks: &HashMap<ObjectId, SinkRuntimeState>,
    pins: &[PinnedNode],
    isolated: Option<ObjectId>,
    viewport_bounds: Aabb,
) -> Option<ObjectId> {
    let bounds = padded_hydration_bounds(viewport_bounds);
    let center = Vec2::new(
        (viewport_bounds.min.x + viewport_bounds.max.x) * 0.5,
        (viewport_bounds.min.y + viewport_bounds.max.y) * 0.5,
    );
    let mut best: Option<(f32, ObjectId)> = None;
    for (sink_id, kind) in live_sinks {
        if !kind.auto_enabled() {
            continue;
        }
        let Some(state) = sinks.get(sink_id) else {
            continue;
        };
        if !state.needs_hydration || state.active_preview.is_some() {
            continue;
        }
        let pinned = pins.iter().any(|p| p.id == *sink_id);
        let targets = if kind.is_ascii() {
            let mut t = doc.connected_ascii_targets(*sink_id);
            t.extend(doc.connected_text_targets(*sink_id));
            t
        } else {
            doc.connected_image_preview_targets(*sink_id)
        };
        let Some(dist_sq) =
            sink_hydration_distance_sq(doc, *sink_id, &targets, pinned, isolated, bounds, center)
        else {
            continue;
        };
        let replace = match best {
            None => true,
            Some((best_dist, best_id)) => {
                (
                    dist_sq.total_cmp(&best_dist),
                    sink_id.index(),
                    sink_id.generation(),
                ) < (
                    std::cmp::Ordering::Equal,
                    best_id.index(),
                    best_id.generation(),
                )
            }
        };
        if replace {
            best = Some((dist_sq, *sink_id));
        }
    }
    best.map(|(_, id)| id)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WireSlashMode {
    #[default]
    Cut,
    Reroute,
}

pub(crate) const MIN_REROUTE_BUNDLE_SPACING: f32 = 36.0;

#[derive(Clone, Debug)]
pub(crate) struct RerouteSlashPreview {
    pub(crate) connections: Vec<ConnectionId>,
    pub(crate) world_center: Vec2,
    pub(crate) screen_center: Point<Pixels>,
    pub(crate) ty: SocketType,
}

fn relax_bundle_positions(raw: &mut [f32], min_spacing: f32) {
    if raw.len() <= 1 {
        return;
    }
    let orig_mean: f32 = raw.iter().sum::<f32>() / raw.len() as f32;
    for i in 1..raw.len() {
        if raw[i] < raw[i - 1] + min_spacing {
            raw[i] = raw[i - 1] + min_spacing;
        }
    }
    let new_mean: f32 = raw.iter().sum::<f32>() / raw.len() as f32;
    let shift = orig_mean - new_mean;
    for s in raw.iter_mut() {
        *s += shift;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum NodeToolMode {
    /// Node tool is active with no pending placement; user browses categories or clicks objects.
    #[default]
    Idle,
    Place(NodeKind),
    GetSocket,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutputPopoverKind {
    Delay,
    AutoSave,
    Resolution,
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveSinkJob {
    pub(crate) job_id: u64,
    /// Upstream signature captured when this job was submitted.
    pub(crate) signature: u64,
    pub(crate) started_at: Instant,
    pub(crate) task_id: Option<TaskId>,
    pub(crate) title: String,
    pub(crate) force_task_manager: bool,
    pub(crate) allow_auto_save: bool,
    pub(crate) is_hydration: bool,
    pub(crate) cancel_flag: Arc<AtomicBool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum SinkEvalUiState {
    #[default]
    Idle,
    Queued,
    Running {
        progress: f32,
        stage: String,
    },
    Cancelled,
    Error(String),
}

#[derive(Default)]
pub(crate) struct SinkRuntimeState {
    pub(crate) last_eval_hash: Option<u64>,
    pub(crate) dirty: bool,
    pub(crate) debounce_due: Option<Instant>,
    pub(crate) debounce_scheduled: bool,
    pub(crate) eval_state: SinkEvalUiState,
    pub(crate) preview_image: Option<Arc<RenderImage>>,
    /// RGBA of the last preview bake. Used when that bake is already full resolution.
    pub(crate) preview_rgba: Option<Arc<[u8]>>,
    /// Encoded PNG/TIFF bytes of the last preview bake when targeting canvas Image objects.
    pub(crate) preview_encoded: Option<Arc<[u8]>>,
    /// Monotonic sequence bumped on each finished preview bake.
    pub(crate) preview_seq: u64,
    /// Per-target-Image sequence already applied to the document.
    pub(crate) applied_targets: HashMap<ObjectId, u64>,
    /// Preserved `NodePayload::height` while `height_locked` is temporarily cleared.
    pub(crate) saved_locked_height: Option<f32>,
    /// Custom extra channels produced by the last preview bake.
    pub(crate) preview_extra_channels: Vec<ExtraChannel>,
    /// True when the evaluated preview image has alpha `< 255`.
    pub(crate) has_transparency: bool,
    /// Names of custom channels present on the evaluated sink output.
    pub(crate) extra_channel_names: Vec<String>,
    pub(crate) preview_dims: Option<(u32, u32)>,
    pub(crate) full_dims: Option<(u32, u32)>,
    pub(crate) last_elapsed_ms: Option<u64>,
    pub(crate) last_saved_path: Option<PathBuf>,
    pub(crate) auto_save_error: Option<String>,
    pub(crate) active_preview: Option<ActiveSinkJob>,
    pub(crate) active_save: Option<ActiveSinkJob>,
    pub(crate) needs_hydration: bool,
    pub(crate) ascii_output: Option<Arc<duckx_render::AsciiEvalOutput>>,
    pub(crate) ascii_preview_lines: Option<Arc<[String]>>,
}

impl SinkRuntimeState {
    fn has_active_job(&self) -> bool {
        self.active_preview.is_some() || self.active_save.is_some()
    }
}

/// Armed "Place" session for one Output Image sink.
///
/// The ghost uses the preview texture. `pixels` is the full-resolution buffer
/// dropped onto the canvas. `pending_screen` locks the drop point while a full
/// bake is still running.
pub(crate) struct OutputImagePlace {
    pub(crate) sink_id: ObjectId,
    pub(crate) preview: Arc<RenderImage>,
    pub(crate) layout_w: f32,
    pub(crate) layout_h: f32,
    pub(crate) pixels: Option<DecodedImage>,
    pub(crate) pending_screen: Option<Vec2>,
    pub(crate) job: Option<ActiveSinkJob>,
    pub(crate) connect_socket: bool,
}

/// Action offered by a node parameter field's right-click context menu.
#[derive(Clone, Debug)]
pub(crate) enum NodeParamMenuTarget {
    Disconnect { socket: SocketKey },
    ResetParam { key: String },
}

/// Open right-click context menu anchored to a node parameter row.
#[derive(Clone, Debug)]
pub(crate) struct NodeParamContextMenu {
    pub(crate) object_id: ObjectId,
    pub(crate) target: NodeParamMenuTarget,
    /// Stage-local cursor position (matches `OpenMenu::at` and `CanvasWorkspace::overlay`).
    pub(crate) position: Point<Pixels>,
}

pub(crate) struct NodeRuntimeState {
    pub(crate) tool_mode: NodeToolMode,
    /// Optional plugin/custom template armed when `tool_mode == NodeToolMode::Place(NodeKind::Custom)`.
    pub(crate) pending_custom_node: Option<duckx_core::CustomNodeData>,
    pub(crate) open_category: Option<NodeCategory>,
    pub(crate) open_subcategory: Option<SharedString>,
    pub(crate) addons_menu_open: bool,
    pub(crate) engine: NodeEvalEngine,
    pub(crate) sinks: HashMap<ObjectId, SinkRuntimeState>,
    pub(crate) output_popover: Option<(ObjectId, OutputPopoverKind)>,
    pub(crate) color_ramp_selected_stop: HashMap<ObjectId, usize>,
    pub(crate) color_ramp_tools_popover: Option<ObjectId>,
    pub(crate) model_info_popover: Option<ObjectId>,
    pub(crate) output_place: Option<OutputImagePlace>,
    /// Selected node(s) armed for Duplicate with Wire. The ghosts follow the
    /// cursor until a click places the copies and reconnects their wires.
    pub(crate) wire_duplicate: Option<Vec<ObjectId>>,
    pub(crate) flow: NodeConnectFlow<ObjectId>,
    /// Stage-local point where the socket menu was opened.
    pub(crate) picker_cursor: Option<Point<Pixels>>,
    /// Front-most object under the pointer during Pull Socket or a carried wire.
    pub(crate) hover_target: Option<ObjectId>,
    /// Stage-local cursor position tracked during Pull Socket mode.
    pub(crate) socket_cursor: Option<Point<Pixels>>,
    /// Search panel opened by clicking empty canvas while carrying a wire.
    pub(crate) place_picker: Option<WirePlacePicker>,
    pub(crate) place_generation: u64,
    pub(crate) wire_cut: Option<NodeWireCut>,
    pub(crate) hovered_wire: Option<ConnectionId>,
    pub(crate) hovered_wire_cursor: Option<Point<Pixels>>,
    /// Socket list opened when a moved wire is released on an object with several compatible sockets.
    pub(crate) wire_move_picker: Option<WireMovePicker>,
    pub(crate) param_context_menu: Option<NodeParamContextMenu>,
    pub(crate) pump_scheduled: bool,
    pub(crate) outline_cache: HashMap<ObjectId, u64>,
    pub(crate) outline_status: HashMap<ObjectId, String>,
    pub(crate) outline_target_ref_font_size: HashMap<(ObjectId, ObjectId), f32>,
    pub(crate) fill_stroke_cache: HashMap<ObjectId, u64>,
    pub(crate) fill_stroke_status: HashMap<ObjectId, String>,
    pub(crate) node_errors: HashMap<ObjectId, String>,
    pub(crate) scope_telemetry: HashMap<ObjectId, Arc<duckx_render::NodeScopeTelemetry>>,
    pub(crate) last_sync_epoch: Option<u64>,
    pub(crate) has_any_node: bool,
    pub(crate) suppress_initial_eval: bool,
    pub(crate) fs_meta_cache: HashMap<PathBuf, (Instant, Option<(u64, u128)>)>,
    pub(crate) auto_save_dir_cache: HashMap<PathBuf, (Instant, bool)>,
    /// Stage-space parameter cards. Order is paint order. The last entry is in front.
    /// Editor runtime only. Not undoable and not serialized.
    pub(crate) pins: Vec<PinnedNode>,
    pub(crate) pin_drag: Option<PinDrag>,
}

/// A node parameter card stuck to the stage.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PinnedNode {
    pub id: ObjectId,
    /// Stage-local top-left. Independent of viewport pan and zoom.
    pub origin: Point<Pixels>,
}

/// Active drag of a [`PinnedNode`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct PinDrag {
    pub id: ObjectId,
    /// Stage-local cursor minus origin at mouse-down.
    pub grab: Point<Pixels>,
}

/// Drop target chooser for a wire whose endpoint is being moved.
pub(crate) struct WireMovePicker {
    pub(crate) connection: ConnectionId,
    pub(crate) end: SocketDir,
    pub(crate) target: ObjectId,
    pub(crate) cursor: Point<Pixels>,
}

/// Click point for the "place a node and connect" combobox.
pub(crate) struct WirePlacePicker {
    pub(crate) cursor: Point<Pixels>,
    pub(crate) world: Vec2,
    pub(crate) generation: u64,
}

impl Default for NodeRuntimeState {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeRuntimeState {
    pub(crate) fn new() -> Self {
        Self {
            tool_mode: NodeToolMode::default(),
            pending_custom_node: None,
            open_category: None,
            open_subcategory: None,
            addons_menu_open: false,
            engine: NodeEvalEngine::new(),
            sinks: HashMap::new(),
            output_popover: None,
            color_ramp_selected_stop: HashMap::new(),
            color_ramp_tools_popover: None,
            model_info_popover: None,
            output_place: None,
            wire_duplicate: None,
            flow: NodeConnectFlow::Idle,
            picker_cursor: None,
            hover_target: None,
            socket_cursor: None,
            place_picker: None,
            place_generation: 0,
            wire_cut: None,
            hovered_wire: None,
            hovered_wire_cursor: None,
            wire_move_picker: None,
            param_context_menu: None,
            pump_scheduled: false,
            outline_cache: HashMap::new(),
            outline_status: HashMap::new(),
            outline_target_ref_font_size: HashMap::new(),
            fill_stroke_cache: HashMap::new(),
            fill_stroke_status: HashMap::new(),
            node_errors: HashMap::new(),
            scope_telemetry: HashMap::new(),
            last_sync_epoch: None,
            has_any_node: false,
            suppress_initial_eval: true,
            fs_meta_cache: HashMap::new(),
            auto_save_dir_cache: HashMap::new(),
            pins: Vec::new(),
            pin_drag: None,
        }
    }

    pub(crate) fn close_popovers(&mut self) {
        self.open_category = None;
        self.open_subcategory = None;
        self.addons_menu_open = false;
        self.output_popover = None;
        self.color_ramp_tools_popover = None;
        self.model_info_popover = None;
        self.flow.cancel();
        self.picker_cursor = None;
        self.hover_target = None;
        self.socket_cursor = None;
        self.place_picker = None;
        self.wire_move_picker = None;
        self.param_context_menu = None;
    }

    pub(crate) fn reset(&mut self) {
        self.engine.cancel_all();
        self.engine.invalidate_cache();
        self.sinks.clear();
        self.open_category = None;
        self.open_subcategory = None;
        self.addons_menu_open = false;
        self.output_popover = None;
        self.color_ramp_selected_stop.clear();
        self.color_ramp_tools_popover = None;
        self.model_info_popover = None;
        self.output_place = None;
        self.wire_duplicate = None;
        self.flow.cancel();
        self.picker_cursor = None;
        self.hover_target = None;
        self.socket_cursor = None;
        self.place_picker = None;
        self.wire_cut = None;
        self.hovered_wire = None;
        self.hovered_wire_cursor = None;
        self.wire_move_picker = None;
        self.param_context_menu = None;
        self.pump_scheduled = false;
        self.outline_cache.clear();
        self.outline_status.clear();
        self.outline_target_ref_font_size.clear();
        self.fill_stroke_cache.clear();
        self.fill_stroke_status.clear();
        self.node_errors.clear();
        self.scope_telemetry.clear();
        self.last_sync_epoch = None;
        self.has_any_node = false;
        self.suppress_initial_eval = true;
        self.fs_meta_cache.clear();
        self.auto_save_dir_cache.clear();
        self.tool_mode = NodeToolMode::default();
        self.pending_custom_node = None;
        self.pins.clear();
        self.pin_drag = None;
    }
}

/// Normalizes an auto-save path relative to `doc_path.parent()` (with forward slashes)
/// if inside the document folder, or falls back to the cleaned absolute path.
pub(crate) fn normalize_auto_save_path(chosen: &Path, doc_path: Option<&Path>) -> String {
    if let Some(doc_file) = doc_path
        && let Some(doc_dir) = doc_file.parent()
        && let Ok(rel) = chosen.strip_prefix(doc_dir)
    {
        return rel.to_string_lossy().replace('\\', "/");
    }
    chosen.to_string_lossy().into_owned()
}

/// Resolves a stored auto-save path (relative to `.duckx` folder or absolute) and reports
/// whether its parent directory already exists on disk. Never creates directories.
pub(crate) fn resolve_auto_save_path(stored: &str, doc_path: Option<&Path>) -> (PathBuf, bool) {
    let resolved = resolve_auto_save_path_only(stored, doc_path);
    let parent_exists = resolved
        .parent()
        .is_some_and(|parent| !parent.as_os_str().is_empty() && parent.is_dir());
    (resolved, parent_exists)
}

fn resolve_auto_save_path_only(stored: &str, doc_path: Option<&Path>) -> PathBuf {
    let candidate = PathBuf::from(stored);
    if candidate.is_relative() {
        if let Some(doc_dir) = doc_path.and_then(Path::parent) {
            doc_dir.join(&candidate)
        } else {
            candidate
        }
    } else {
        candidate
    }
}

fn cached_auto_save_parent_exists(
    cache: &mut HashMap<PathBuf, (Instant, bool)>,
    stored: &str,
    doc_path: Option<&Path>,
    now: Instant,
    skip_disk_probe: bool,
) -> bool {
    let resolved = resolve_auto_save_path_only(stored, doc_path);
    let Some(parent) = resolved.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return false;
    };
    if let Some(&(checked_at, exists)) = cache.get(parent)
        && (skip_disk_probe || now.duration_since(checked_at) < FS_PROBE_TTL)
    {
        return exists;
    }
    if skip_disk_probe {
        return true;
    }
    let exists = parent.is_dir();
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(parent.to_path_buf(), (now, exists));
    exists
}

fn read_fs_meta_stamp(path: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis());
    Some((meta.len(), modified_ms))
}

/// Stable hash covering computation-affecting upstream topology, source assets,
/// node parameters, and preview resolution (ignoring transform, auto flags, or save path).
pub(crate) fn upstream_eval_signature(doc: &Document, sink_id: ObjectId) -> u64 {
    upstream_eval_signature_with_fs(doc, sink_id, &mut |path| read_fs_meta_stamp(path))
}

type FsMetaCache = HashMap<PathBuf, (Instant, Option<(u64, u128)>)>;

fn cached_upstream_eval_signature(
    doc: &Document,
    sink_id: ObjectId,
    cache: &mut FsMetaCache,
    now: Instant,
    skip_disk_probe: bool,
) -> u64 {
    upstream_eval_signature_with_fs(doc, sink_id, &mut |path| {
        if let Some(&(checked_at, stamp)) = cache.get(path)
            && (skip_disk_probe || now.duration_since(checked_at) < FS_PROBE_TTL)
        {
            return stamp;
        }
        if skip_disk_probe {
            return None;
        }
        let stamp = read_fs_meta_stamp(path);
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), (now, stamp));
        stamp
    })
}

fn object_feeds_rasterize(doc: &Document, id: ObjectId) -> bool {
    let mut visited = HashSet::new();
    let mut stack = Vec::new();
    for (_, conn) in doc.connections_from(id) {
        if matches!(
            conn.from_socket,
            SocketKey::OBJECT | SocketKey::PATH | SocketKey::TEXT
        ) {
            stack.push(conn.to_object);
        }
    }
    while let Some(curr) = stack.pop() {
        if !visited.insert(curr) {
            continue;
        }
        if let Some(Payload::Node(node)) = doc.object_payload(curr) {
            match &node.params {
                NodeParams::Rasterize { .. } => return true,
                NodeParams::CreateOutline { .. }
                | NodeParams::FillStroke { .. }
                | NodeParams::NodeGroup(_)
                | NodeParams::Reroute
                | NodeParams::IfElse { .. }
                | NodeParams::GroupInput
                | NodeParams::GroupOutput => {
                    for (_, conn) in doc.connections_from(curr) {
                        stack.push(conn.to_object);
                    }
                }
                _ => {}
            }
        }
    }
    false
}

fn upstream_eval_signature_with_fs(
    doc: &Document,
    sink_id: ObjectId,
    fs_meta: &mut impl FnMut(&Path) -> Option<(u64, u128)>,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let subgraph = doc.upstream_subgraph(sink_id);
    subgraph.len().hash(&mut hasher);

    for obj_id in subgraph {
        obj_id.index().hash(&mut hasher);
        obj_id.generation().hash(&mut hasher);
        if let Some(payload) = doc.object_payload_ref(obj_id) {
            match payload {
                Payload::Image(img) => {
                    1u8.hash(&mut hasher);
                    img.asset.hash(&mut hasher);
                    if object_feeds_rasterize(doc, obj_id) {
                        doc.raster_source_stamp(obj_id).hash(&mut hasher);
                    }
                }
                Payload::Node(node) => {
                    2u8.hash(&mut hasher);
                    node.params.eval_hash(&mut hasher);
                    if let NodeParams::ImageInput { source } = &node.params
                        && let duckx_core::ImageInputSource::Path(path) =
                            duckx_core::ImageInputSource::parse(source)
                        && let Some((len, modified_ms)) = fs_meta(Path::new(&path))
                    {
                        len.hash(&mut hasher);
                        modified_ms.hash(&mut hasher);
                    }
                }
                _ => {
                    3u8.hash(&mut hasher);
                    payload.size().x.to_bits().hash(&mut hasher);
                    payload.size().y.to_bits().hash(&mut hasher);
                    match payload {
                        Payload::Text(t) => {
                            t.content.hash(&mut hasher);
                            t.color.r.to_bits().hash(&mut hasher);
                            t.color.g.to_bits().hash(&mut hasher);
                            t.color.b.to_bits().hash(&mut hasher);
                            t.color.a.to_bits().hash(&mut hasher);
                        }
                        Payload::Markdown(md) => md.markdown.hash(&mut hasher),
                        Payload::CodeBlock(code) => code.code.hash(&mut hasher),
                        Payload::Bookmark(bm) => bm.label.hash(&mut hasher),
                        Payload::AsciiArtboard(ascii) => {
                            ascii.grid_width.hash(&mut hasher);
                            ascii.grid_height.hash(&mut hasher);
                            ascii.cell_width.to_bits().hash(&mut hasher);
                            ascii.cell_height.to_bits().hash(&mut hasher);
                            ascii.font_size.to_bits().hash(&mut hasher);
                            ascii.cells.as_ref().hash(&mut hasher);
                            ascii.show_grid.hash(&mut hasher);
                            let theme_tag: u8 = match ascii.theme {
                                duckx_core::DocumentTheme::Light => 0,
                                duckx_core::DocumentTheme::Dark => 1,
                            };
                            theme_tag.hash(&mut hasher);
                        }
                        Payload::ColorPalette(pal) => {
                            for s in &pal.swatches {
                                s.color.r.to_bits().hash(&mut hasher);
                                s.color.g.to_bits().hash(&mut hasher);
                                s.color.b.to_bits().hash(&mut hasher);
                                s.color.a.to_bits().hash(&mut hasher);
                            }
                        }
                        _ => {}
                    }
                    if object_feeds_rasterize(doc, obj_id) {
                        doc.raster_source_stamp(obj_id).hash(&mut hasher);
                    }
                }
            }
        }
        for (_, conn) in doc.connections_to(obj_id) {
            conn.from_object.index().hash(&mut hasher);
            conn.from_object.generation().hash(&mut hasher);
            conn.from_socket.hash(&mut hasher);
            conn.to_socket.hash(&mut hasher);
        }
        let mut feeds = doc.input_feeds(obj_id);
        feeds.sort_by_key(|(to_sock, from_obj, from_sock)| {
            (
                to_sock.as_str(),
                from_obj.index(),
                from_obj.generation(),
                from_sock.as_str(),
            )
        });
        feeds.len().hash(&mut hasher);
        for (to_socket, from_object, from_socket) in feeds {
            to_socket.hash(&mut hasher);
            from_object.index().hash(&mut hasher);
            from_object.generation().hash(&mut hasher);
            from_socket.hash(&mut hasher);
        }
    }
    hasher.finish()
}

pub(crate) fn socket_type_to_ui(ty: SocketType) -> SocketTypeUi {
    match ty {
        SocketType::Number => SocketTypeUi::Number,
        SocketType::Text => SocketTypeUi::Text,
        SocketType::Color => SocketTypeUi::Color,
        SocketType::Image => SocketTypeUi::Image,
        SocketType::Vec2 => SocketTypeUi::Vec2,
        SocketType::Bool => SocketTypeUi::Bool,
        SocketType::Path => SocketTypeUi::Path,
        SocketType::Style => SocketTypeUi::Style,
        SocketType::Object => SocketTypeUi::Object,
        SocketType::Handle => SocketTypeUi::Handle,
        SocketType::Any => SocketTypeUi::Any,
    }
}

/// Wire endpoint anchor for `id`. Compact [`NodeKind::Reroute`] dots anchor directly
/// on their circular left/right rim; all other objects use their `SocketStack` slot.
pub(crate) fn node_wire_anchor(
    doc: &Document,
    bounds: Bounds<Pixels>,
    id: ObjectId,
    side: SocketDirectionUi,
    sockets: &[SocketDefUi],
    key: &str,
    stack_width: f32,
) -> Option<Point<Pixels>> {
    if doc.is_reroute(id) {
        let x = match side {
            SocketDirectionUi::Input => bounds.left(),
            SocketDirectionUi::Output => bounds.right(),
        };
        let y = bounds.top() + bounds.size.height * 0.5;
        return Some(point(x, y));
    }
    gpui_duckx::socket_wire_anchor_by_key_with_width(bounds, side, sockets, key, stack_width)
}

pub(crate) fn socket_display_label(doc: &Document, id: ObjectId, key: SocketKey) -> String {
    if let Some(label) = group_interface_label(doc, id, key) {
        return label;
    }
    if let Some(Payload::Node(node)) = doc.object_payload(id) {
        match &node.params {
            NodeParams::Channels {
                custom_channels, ..
            } => {
                if let Some(idx) = key.custom_channel_index() {
                    let raw = custom_channels.get(idx).map(String::as_str).unwrap_or("");
                    return resolved_custom_channel_name(raw, idx);
                }
            }
            NodeParams::BlendingEffect { layers } => {
                if let Some(idx) = key.blend_layer_image_index() {
                    let raw = layers.get(idx).map(|l| l.name.as_str()).unwrap_or("");
                    return resolved_blend_layer_name(raw, idx);
                }
                if let Some(idx) = key.blend_layer_opacity_index() {
                    let raw = layers.get(idx).map(|l| l.name.as_str()).unwrap_or("");
                    return format!("{} Opacity", resolved_blend_layer_name(raw, idx));
                }
            }
            NodeParams::Math { op, .. } => {
                let (la, lb, lc) = op.input_labels();
                if key == SocketKey::A && !la.is_empty() {
                    return la.to_string();
                }
                if key == SocketKey::B && !lb.is_empty() {
                    return lb.to_string();
                }
                if key == SocketKey::C && !lc.is_empty() {
                    return lc.to_string();
                }
            }
            NodeParams::VectorMath { op, .. } => {
                let (la, lb, lc, ls) = op.input_labels();
                if key == SocketKey::VECTOR_A && !la.is_empty() {
                    return la.to_string();
                }
                if key == SocketKey::VECTOR_B && !lb.is_empty() {
                    return lb.to_string();
                }
                if key == SocketKey::VECTOR_C && !lc.is_empty() {
                    return lc.to_string();
                }
                if key == SocketKey::SCALE && !ls.is_empty() {
                    return ls.to_string();
                }
            }
            _ => {}
        }
    }
    if let Some(Payload::ColorPalette(pal)) = doc.object_payload_ref(id)
        && let Some(idx) = key.palette_color_index()
        && let Some(swatch) = pal.swatches.get(idx)
    {
        return swatch.name.to_string();
    }
    key.display_label().to_string()
}

fn group_interface_label(doc: &Document, id: ObjectId, key: SocketKey) -> Option<String> {
    let Payload::Node(node) = doc.object_payload(id)? else {
        return None;
    };
    match &node.params {
        NodeParams::NodeGroup(data) => {
            return data.port(key).map(|port| port.display_label().to_string());
        }
        NodeParams::GroupInput | NodeParams::GroupOutput => {}
        _ => return None,
    }
    let group = nearest_node_group_parent(doc, id)?;
    let Payload::Node(group_node) = doc.object_payload(group)? else {
        return None;
    };
    let NodeParams::NodeGroup(data) = &group_node.params else {
        return None;
    };
    data.port(key).map(|port| port.display_label().to_string())
}

pub(crate) fn object_sockets_ui(doc: &Document, id: ObjectId) -> Vec<SocketDefUi> {
    let mut defs = Vec::new();
    for def in doc.object_sockets(id).iter() {
        let connected = match def.dir {
            SocketDir::In => doc.connection_to_input(id, def.key).is_some(),
            SocketDir::Out => doc
                .connections_from(id)
                .into_iter()
                .any(|(_, conn)| conn.from_socket == def.key),
        };
        let label = socket_display_label(doc, id, def.key);
        let mut ui = match def.dir {
            SocketDir::In => SocketDefUi::input(def.key.as_str(), label, socket_type_to_ui(def.ty)),
            SocketDir::Out => {
                SocketDefUi::output(def.key.as_str(), label, socket_type_to_ui(def.ty))
            }
        };
        if connected {
            ui = ui.connected(true);
        }
        if def.mask {
            ui = ui.also_accepts(SocketTypeUi::Image);
        }
        if let Some(tag) = def.handle_tag {
            ui = ui.handle_tag(tag.as_str());
        }
        if let Some(Payload::ColorPalette(pal)) = doc.object_payload_ref(id)
            && let Some(idx) = def.key.palette_color_index()
            && let Some(swatch) = pal.swatches.get(idx)
        {
            ui = ui.dot_color(crate::editor::ui_color(swatch.color));
        }
        defs.push(ui);
    }
    defs
}

pub(crate) fn driven_sources_ui(doc: &Document, id: ObjectId) -> Vec<(SharedString, SharedString)> {
    let mut sources = Vec::new();
    for (_, conn) in doc.connections_to(id) {
        let from_name = doc
            .object(conn.from_object)
            .map(|o| o.name().trim())
            .filter(|name| !name.is_empty())
            .unwrap_or("Source");
        let from_label = socket_display_label(doc, conn.from_object, conn.from_socket);
        sources.push((
            SharedString::from(conn.to_socket.as_str()),
            SharedString::from(format!("{from_name}.{from_label}")),
        ));
    }
    sources
}

pub(crate) fn endpoint_visible(doc: &Document, id: ObjectId, isolated: Option<ObjectId>) -> bool {
    shown_on_canvas(doc, id, isolated)
        && isolated.is_none_or(|group_id| {
            is_node_group(doc, group_id) || is_in_group_subtree(doc, id, group_id)
        })
}

/// Visible and in the open edit scope. Outside a node group the object still paints,
/// but it sits behind the backdrop and does not take clicks or wire hits.
pub(crate) fn endpoint_editable(doc: &Document, id: ObjectId, isolated: Option<ObjectId>) -> bool {
    endpoint_visible(doc, id, isolated)
        && isolated.is_none_or(|scope| in_edit_scope(doc, id, scope))
}

pub(crate) fn object_screen_bounds(
    doc: &Document,
    viewport: Viewport,
    id: ObjectId,
) -> Option<Bounds<Pixels>> {
    let obj = doc.object(id)?;
    let size_world = doc.object_payload(id)?.size();
    let transform = obj.transform();
    let zoom = viewport.zoom();
    let w = (size_world.x * transform.scale.x).abs() * zoom;
    let h = (size_world.y * transform.scale.y).abs() * zoom;
    let center = viewport.world_to_screen(Vec2::new(
        transform.translation.x + size_world.x * 0.5,
        transform.translation.y + size_world.y * 0.5,
    ));
    Some(Bounds {
        origin: point(px(center.x - w * 0.5), px(center.y - h * 0.5)),
        size: size(px(w), px(h)),
    })
}

pub(crate) fn sink_display_title(doc: &Document, sink_id: ObjectId) -> String {
    let name = doc
        .object(sink_id)
        .map(|o| o.name().trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("Output Image");
    format!("Node: {name}")
}

fn hash_fill_stroke_chain(
    doc: &Document,
    id: ObjectId,
    hasher: &mut DefaultHasher,
    seen: &mut HashSet<ObjectId>,
) {
    if seen.len() >= 32 || !seen.insert(id) {
        return;
    }
    id.hash(hasher);
    doc.object(id)
        .map(|object| object.generation())
        .hash(hasher);
    let Some(payload) = doc.object_payload(id) else {
        return;
    };
    match payload {
        Payload::Node(node) if matches!(node.params, NodeParams::FillStroke { .. }) => {
            for key in [
                SocketKey::PATH,
                SocketKey::FILL,
                SocketKey::STROKE,
                SocketKey::WIDTH,
            ] {
                if let Some((_, conn)) = doc.connection_to_input(id, key) {
                    hash_fill_stroke_chain(doc, conn.from_object, hasher, seen);
                }
                if let Some((from_object, _)) = doc.effective_input(id, key) {
                    hash_fill_stroke_chain(doc, from_object, hasher, seen);
                }
            }
            let _ = node;
        }
        Payload::Node(node) if matches!(node.params, NodeParams::Reroute) => {
            if let Some((_, conn)) = doc.connection_to_input(id, SocketKey::INPUT) {
                hash_fill_stroke_chain(doc, conn.from_object, hasher, seen);
            }
        }
        Payload::Node(node) if matches!(node.params, NodeParams::IfElse { .. }) => {
            node.params.eval_hash(hasher);
            for key in [SocketKey::CONDITION, SocketKey::TRUE, SocketKey::FALSE] {
                if let Some((_, conn)) = doc.connection_to_input(id, key) {
                    hash_fill_stroke_chain(doc, conn.from_object, hasher, seen);
                }
            }
        }
        Payload::Node(node) if matches!(node.params, NodeParams::ColorRamp(_)) => {
            if let Some((from_object, _)) = doc.effective_input(id, SocketKey::FACTOR) {
                hash_fill_stroke_chain(doc, from_object, hasher, seen);
            }
            let _ = node;
        }
        Payload::Node(node) if matches!(node.params, NodeParams::CreateOutline { .. }) => {
            if let Some((_, conn)) = doc.connection_to_input(id, SocketKey::TEXT) {
                hash_fill_stroke_chain(doc, conn.from_object, hasher, seen);
            }
            if let Some((text_id, text)) = doc.connected_text_source(id) {
                hash_fill_stroke_chain(doc, text_id, hasher, seen);
                text.content.hash(hasher);
                text.font_size.to_bits().hash(hasher);
                text.color.r.to_bits().hash(hasher);
                text.color.g.to_bits().hash(hasher);
                text.color.b.to_bits().hash(hasher);
                text.color.a.to_bits().hash(hasher);
            }
            let _ = node;
        }
        _ => {}
    }
}

pub(crate) fn effective_scalar_input(
    doc: &Document,
    node_id: ObjectId,
    socket: SocketKey,
    fallback: f32,
) -> f32 {
    if let Some((from_object, from_socket)) = doc.effective_input(node_id, socket)
        && let Some(val) = doc.eval_lightweight_output(from_object, from_socket)
        && let Some(num) = val.as_number()
    {
        return num;
    }
    fallback
}

impl Editor {
    pub(crate) fn sync_nodes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reconcile_wire_hover();
        // 1. Drain completed/progress worker events first so cancelled jobs never overwrite newer state.
        let events = self.nodes.engine.poll();
        let mut save_followups: Vec<ObjectId> = Vec::new();
        let mut preview_cache_updates: Vec<(ObjectId, Option<Vec<u8>>)> = Vec::new();
        for ev in events {
            match ev {
                NodeEvalEvent::Progress {
                    sink_id,
                    job_id,
                    lane,
                    progress,
                    stage,
                } => {
                    if lane == NodeJobLane::Place {
                        self.note_output_place_progress(sink_id, job_id, progress, stage);
                        continue;
                    }
                    if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
                        let task_id = match lane {
                            NodeJobLane::Preview => sink
                                .active_preview
                                .as_ref()
                                .filter(|j| j.job_id == job_id)
                                .and_then(|j| j.task_id),
                            NodeJobLane::FullSave => sink
                                .active_save
                                .as_ref()
                                .filter(|j| j.job_id == job_id)
                                .and_then(|j| j.task_id),
                            NodeJobLane::Place => None,
                        };
                        if lane == NodeJobLane::Preview
                            && sink
                                .active_preview
                                .as_ref()
                                .is_some_and(|j| j.job_id == job_id)
                        {
                            sink.eval_state = SinkEvalUiState::Running {
                                progress,
                                stage: stage.clone(),
                            };
                        }
                        if let Some(tid) = task_id {
                            self.tasks.update_progress(tid, Some(progress), Some(stage));
                        }
                    }
                }
                NodeEvalEvent::Preview {
                    sink_id,
                    job_id,
                    lane,
                    image,
                } => {
                    if lane == NodeJobLane::Preview
                        && let Some(sink) = self.nodes.sinks.get_mut(&sink_id)
                        && sink
                            .active_preview
                            .as_ref()
                            .is_some_and(|j| j.job_id == job_id)
                        && let Some(uploaded) =
                            crate::images::upload_rgba(image.width, image.height, &image.rgba)
                    {
                        sink.preview_image = Some(uploaded);
                        sink.preview_dims = Some((image.width, image.height));
                        cx.notify();
                    }
                }
                NodeEvalEvent::Log {
                    sink_id,
                    job_id,
                    lane,
                    node_title,
                    message,
                } => {
                    let line = format!("{node_title}: {message}");
                    log::info!("[plugin] {line}");
                    if let Some(sink) = self.nodes.sinks.get(&sink_id) {
                        let task_id = match lane {
                            NodeJobLane::Preview => sink
                                .active_preview
                                .as_ref()
                                .filter(|j| j.job_id == job_id)
                                .and_then(|j| j.task_id),
                            NodeJobLane::FullSave => sink
                                .active_save
                                .as_ref()
                                .filter(|j| j.job_id == job_id)
                                .and_then(|j| j.task_id),
                            NodeJobLane::Place => None,
                        };
                        if let Some(tid) = task_id {
                            self.tasks.update_progress(tid, None, Some(line));
                        }
                    }
                }
                NodeEvalEvent::Finished {
                    sink_id,
                    job_id,
                    lane,
                    image,
                    full_dims,
                    bgra,
                    encoded_asset,
                    preview_cache,
                    saved_path,
                    ascii_output,
                    node_telemetry,
                    elapsed_ms,
                } => {
                    for (nid, tel) in node_telemetry {
                        self.nodes.scope_telemetry.insert(nid, tel);
                    }
                    if lane == NodeJobLane::Place {
                        self.finish_output_place_job(sink_id, job_id, image, cx);
                        continue;
                    }
                    if let Some(ascii_out) = ascii_output {
                        let mut clear_errors_for: Option<ObjectId> = None;
                        let mut apply_ascii = false;
                        if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
                            let matches = sink
                                .active_preview
                                .as_ref()
                                .is_some_and(|j| j.job_id == job_id);
                            if !matches {
                                continue;
                            }
                            if let Some(job) = sink.active_preview.take()
                                && let Some(tid) = job.task_id
                            {
                                self.tasks.complete(tid, None);
                            }
                            let lines: Vec<String> = ascii_out
                                .to_plain_text()
                                .lines()
                                .take(24)
                                .map(String::from)
                                .collect();
                            sink.ascii_output = Some(Arc::new(ascii_out));
                            sink.ascii_preview_lines = Some(Arc::from(lines));
                            sink.preview_seq = sink.preview_seq.wrapping_add(1).max(1);
                            sink.full_dims = Some(full_dims);
                            sink.last_elapsed_ms = Some(elapsed_ms);
                            sink.dirty = false;
                            sink.eval_state = SinkEvalUiState::Idle;
                            clear_errors_for = Some(sink_id);
                            apply_ascii = true;
                        }
                        if apply_ascii {
                            self.apply_ascii_sink_to_targets(sink_id);
                        }
                        if let Some(sid) = clear_errors_for {
                            self.clear_upstream_node_errors(sid);
                        }
                        continue;
                    }
                    let rendered = bgra.and_then(|buf| upload_bgra(image.width, image.height, buf));
                    let targets = if lane == NodeJobLane::Preview {
                        self.session
                            .document()
                            .connected_image_preview_targets(sink_id)
                    } else {
                        Vec::new()
                    };
                    let mut apply_fresh: Option<(DecodedImage, Option<Arc<RenderImage>>)> = None;
                    let mut clear_errors_for: Option<ObjectId> = None;
                    if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
                        match lane {
                            NodeJobLane::Preview => {
                                let matches = sink
                                    .active_preview
                                    .as_ref()
                                    .is_some_and(|j| j.job_id == job_id);
                                if !matches {
                                    continue;
                                }
                                let finished_job = sink.active_preview.take();
                                let job_allows_auto_save =
                                    finished_job.as_ref().is_some_and(|j| j.allow_auto_save);
                                if let Some(job) = finished_job
                                    && let Some(tid) = job.task_id
                                {
                                    self.tasks.complete(tid, None);
                                }
                                sink.preview_rgba = Some(Arc::clone(&image.rgba));
                                sink.preview_encoded = encoded_asset.map(Arc::from);
                                sink.preview_seq = sink.preview_seq.wrapping_add(1).max(1);
                                sink.has_transparency = image.has_transparency();
                                sink.preview_extra_channels = image.extra_channels.clone();
                                sink.extra_channel_names = image.extra_channel_names();
                                sink.preview_dims = Some((image.width, image.height));
                                sink.full_dims = Some(full_dims);
                                sink.last_elapsed_ms = Some(elapsed_ms);
                                sink.dirty = false;
                                sink.eval_state = SinkEvalUiState::Idle;
                                clear_errors_for = Some(sink_id);
                                if targets.is_empty() {
                                    sink.preview_image = rendered;
                                    if let Some(bytes) = preview_cache {
                                        preview_cache_updates.push((sink_id, Some(bytes)));
                                    }
                                } else {
                                    sink.preview_image = None;
                                    apply_fresh = Some((image, rendered));
                                    preview_cache_updates.push((sink_id, None));
                                }
                                if let Some(path) = saved_path {
                                    sink.last_saved_path = Some(path);
                                    sink.auto_save_error = None;
                                } else if job_allows_auto_save
                                    && let Some(Payload::Node(node)) =
                                        self.session.document().object_payload(sink_id)
                                    && let NodeParams::ImageOutput(settings) = &node.params
                                    && settings.auto_save_enabled
                                {
                                    save_followups.push(sink_id);
                                }
                            }
                            NodeJobLane::FullSave => {
                                let matches = sink
                                    .active_save
                                    .as_ref()
                                    .is_some_and(|j| j.job_id == job_id);
                                if !matches {
                                    continue;
                                }
                                if let Some(job) = sink.active_save.take()
                                    && let Some(tid) = job.task_id
                                {
                                    let detail = saved_path
                                        .as_ref()
                                        .map(|p| format!("Saved {}", p.display()));
                                    self.tasks.complete(tid, detail);
                                }
                                if let Some(path) = saved_path {
                                    sink.last_saved_path = Some(path);
                                    sink.auto_save_error = None;
                                }
                            }
                            NodeJobLane::Place => {}
                        }
                    }
                    if let Some(fresh) = apply_fresh {
                        self.apply_sink_preview_to_targets(sink_id, &targets, Some(fresh));
                    }
                    if let Some(sid) = clear_errors_for {
                        self.clear_upstream_node_errors(sid);
                    }
                }
                NodeEvalEvent::Cancelled {
                    sink_id,
                    job_id,
                    lane,
                } => {
                    if lane == NodeJobLane::Place {
                        self.note_output_place_cancelled(sink_id, job_id);
                        continue;
                    }
                    if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
                        match lane {
                            NodeJobLane::Preview => {
                                if sink
                                    .active_preview
                                    .as_ref()
                                    .is_some_and(|j| j.job_id == job_id)
                                {
                                    if let Some(job) = sink.active_preview.take()
                                        && let Some(tid) = job.task_id
                                    {
                                        self.tasks.mark_cancelled(tid, None);
                                    }
                                    sink.dirty = true;
                                    sink.eval_state = SinkEvalUiState::Cancelled;
                                }
                            }
                            NodeJobLane::FullSave => {
                                if let Some(job) = sink.active_save.take_if(|j| j.job_id == job_id)
                                    && let Some(tid) = job.task_id
                                {
                                    self.tasks.mark_cancelled(tid, None);
                                }
                            }
                            NodeJobLane::Place => {}
                        }
                    }
                }
                NodeEvalEvent::Failed {
                    sink_id,
                    job_id,
                    lane,
                    failed_node_id,
                    error,
                } => {
                    // The edit is already in the document. A job started against the
                    // previous graph was interrupted by that edit, even when the worker
                    // returned an error such as "No image connected".
                    if lane == NodeJobLane::Place {
                        self.fail_output_place_job(sink_id, job_id, error, cx);
                        continue;
                    }
                    let live_sig = upstream_eval_signature(self.session.document(), sink_id);
                    if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
                        match lane {
                            NodeJobLane::Preview => {
                                let superseded = sink.active_preview.as_ref().is_some_and(|job| {
                                    job.job_id == job_id
                                        && (job.signature != live_sig
                                            || job
                                                .cancel_flag
                                                .load(std::sync::atomic::Ordering::Relaxed))
                                });
                                if sink
                                    .active_preview
                                    .as_ref()
                                    .is_some_and(|j| j.job_id == job_id)
                                {
                                    if let Some(job) = sink.active_preview.take()
                                        && let Some(tid) = job.task_id
                                    {
                                        if superseded {
                                            self.tasks.mark_cancelled(tid, None);
                                        } else {
                                            self.tasks.fail(tid, error.clone());
                                        }
                                    }
                                    sink.dirty = true;
                                    if !superseded
                                        && let Some(nid) = failed_node_id
                                    {
                                        self.nodes.node_errors.insert(nid, error.clone());
                                    }
                                    sink.eval_state = if superseded {
                                        SinkEvalUiState::Idle
                                    } else {
                                        SinkEvalUiState::Error(error)
                                    };
                                }
                            }
                            NodeJobLane::FullSave => {
                                let superseded = sink.active_save.as_ref().is_some_and(|job| {
                                    job.job_id == job_id
                                        && (job.signature != live_sig
                                            || job
                                                .cancel_flag
                                                .load(std::sync::atomic::Ordering::Relaxed))
                                });
                                if sink
                                    .active_save
                                    .as_ref()
                                    .is_some_and(|j| j.job_id == job_id)
                                {
                                    if let Some(job) = sink.active_save.take()
                                        && let Some(tid) = job.task_id
                                    {
                                        if superseded {
                                            self.tasks.mark_cancelled(tid, None);
                                        } else {
                                            self.tasks.fail(tid, error.clone());
                                        }
                                    }
                                    if !superseded {
                                        if let Some(nid) = failed_node_id {
                                            self.nodes.node_errors.insert(nid, error.clone());
                                        }
                                        sink.auto_save_error = Some(error);
                                    }
                                }
                            }
                            NodeJobLane::Place => {}
                        }
                    }
                }
            }
        }

        for (sink_id, maybe_bytes) in preview_cache_updates {
            match maybe_bytes {
                Some(bytes) => {
                    self.session.set_output_preview_bytes(sink_id, &bytes);
                }
                None => {
                    self.session.clear_output_preview(sink_id);
                }
            }
        }
        for sink_id in save_followups {
            self.trigger_sink_full_save(sink_id, window, cx);
        }

        // 2. Gather live sink nodes and prune stale runtime entries.
        let doc_epoch = self.session.epoch();
        let modal_structure_dirty = self.session.modal_affects_structure_or_payload();
        let epoch_changed = self.nodes.last_sync_epoch != Some(doc_epoch) || modal_structure_dirty;
        let modal_active = self.session.active_modal().is_some();
        if !self.nodes.has_any_node
            && !modal_structure_dirty
            && self.nodes.last_sync_epoch == Some(doc_epoch)
            && self.nodes.sinks.is_empty()
            && self.nodes.outline_cache.is_empty()
            && self.nodes.fill_stroke_cache.is_empty()
            && self.nodes.output_place.is_none()
            && self.nodes.hovered_wire.is_none()
            && self.nodes.output_popover.is_none()
            && self.nodes.color_ramp_tools_popover.is_none()
            && self.nodes.flow.is_idle()
            && !self.nodes.engine.has_pending()
        {
            self.nodes.suppress_initial_eval = false;
            return;
        }
        let mut live_sinks: Vec<(ObjectId, LiveSinkKind)> = Vec::new();
        let mut has_any_node = false;
        let mut has_outline_node = false;
        let mut has_fill_stroke_node = false;
        {
            let doc = self.session.document();
            for (id, obj) in doc.iter_objects() {
                if let Some(Payload::Node(node)) = doc.payload_ref(obj.payload()) {
                    has_any_node = true;
                    match &node.params {
                        NodeParams::ImageOutput(settings) => {
                            live_sinks.push((id, LiveSinkKind::Image(settings.clone())));
                        }
                        NodeParams::ImageToAscii(_) => {
                            live_sinks.push((id, LiveSinkKind::Ascii));
                        }
                        NodeParams::CreateOutline { .. } => {
                            has_outline_node = true;
                        }
                        NodeParams::FillStroke { .. } => {
                            has_fill_stroke_node = true;
                        }
                        _ => {}
                    }
                }
            }
        }
        self.nodes.has_any_node = has_any_node;
        self.nodes.last_sync_epoch = (!modal_structure_dirty).then_some(doc_epoch);
        let live_set: HashSet<ObjectId> = live_sinks.iter().map(|(id, _)| *id).collect();
        let stale: Vec<ObjectId> = self
            .nodes
            .sinks
            .keys()
            .copied()
            .filter(|id| !live_set.contains(id))
            .collect();
        for id in stale {
            self.nodes.engine.cancel_sink(id);
            if let Some(mut sink) = self.nodes.sinks.remove(&id) {
                if let Some(job) = sink.active_preview.take()
                    && let Some(tid) = job.task_id
                {
                    self.tasks.mark_cancelled(tid, None);
                }
                if let Some(job) = sink.active_save.take()
                    && let Some(tid) = job.task_id
                {
                    self.tasks.mark_cancelled(tid, None);
                }
            }
        }
        if let Some(hovered) = self.nodes.hovered_wire
            && self.session.document().connection(hovered).is_none()
        {
            self.nodes.hovered_wire = None;
            self.nodes.hovered_wire_cursor = None;
        }
        let doc_ref = self.session.document();
        self.nodes
            .flow
            .retain_valid(|id| doc_ref.object(id).is_some());
        if let Some((oid, _)) = self.nodes.output_popover
            && self.session.document().object(oid).is_none()
        {
            self.nodes.output_popover = None;
        }

        // Sync CreateOutline / FillStroke before capturing ImageOutput baselines on frame 1.
        if has_outline_node
            || has_fill_stroke_node
            || !self.nodes.outline_cache.is_empty()
            || !self.nodes.fill_stroke_cache.is_empty()
        {
            let bundled_fonts = super::rasterize::collect_bundled_fonts(cx);
            if has_outline_node || !self.nodes.outline_cache.is_empty() {
                self.sync_create_outline_nodes(bundled_fonts);
            }
            if has_fill_stroke_node || !self.nodes.fill_stroke_cache.is_empty() {
                self.sync_fill_stroke_nodes(bundled_fonts);
            }
        }
        if epoch_changed && self.session.document().connection_count() > 0 {
            self.sync_driven_text_targets();
        }

        // 3. Detect signature changes -> immediate cancel + debounce/auto trigger + full-save check.
        let now = Instant::now();
        let suppress_initial = self.nodes.suppress_initial_eval;
        let mut due_sinks: Vec<ObjectId> = Vec::new();
        let mut soonest_delay: Option<Duration> = None;
        let mut changed_sinks: Vec<ObjectId> = Vec::new();
        let mut height_overrides: Vec<(ObjectId, bool, f32)> = Vec::new();
        let mut apply_cached_targets: Vec<(ObjectId, Vec<ObjectId>)> = Vec::new();
        let mut apply_cached_ascii_targets: Vec<ObjectId> = Vec::new();
        let mut clear_cached_previews: Vec<ObjectId> = Vec::new();

        for (sink_id, sink_kind) in &live_sinks {
            let sig = cached_upstream_eval_signature(
                self.session.document(),
                *sink_id,
                &mut self.nodes.fs_meta_cache,
                now,
                modal_active,
            );
            let is_ascii = sink_kind.is_ascii();
            let auto_enabled = sink_kind.auto_enabled();
            let auto_delay_ms = sink_kind.auto_delay_ms();
            let targets = if is_ascii {
                let mut t = self.session.document().connected_ascii_targets(*sink_id);
                t.extend(self.session.document().connected_text_targets(*sink_id));
                t
            } else {
                self.session
                    .document()
                    .connected_image_preview_targets(*sink_id)
            };
            let sink_height_locked = if is_ascii {
                None
            } else {
                match self.session.document().object_payload_ref(*sink_id) {
                    Some(Payload::Node(node)) if node.height_locked => Some(node.height),
                    _ => None,
                }
            };
            let parent_ok = match sink_kind {
                LiveSinkKind::Image(settings) => settings.auto_save_path.as_deref().map(|stored| {
                    cached_auto_save_parent_exists(
                        &mut self.nodes.auto_save_dir_cache,
                        stored,
                        self.doc_io.path.as_deref(),
                        now,
                        modal_active,
                    )
                }),
                LiveSinkKind::Ascii => None,
            };
            let has_image_input = self
                .session
                .document()
                .effective_input(*sink_id, SocketKey::IMAGE)
                .is_some();
            let sink = self.nodes.sinks.entry(*sink_id).or_default();

            // Clear missing-folder warning if folder appeared or path cleared.
            if let Some(parent_ok) = parent_ok {
                if !parent_ok {
                    sink.auto_save_error = Some(
                        "Save folder does not exist (directories are not created automatically)."
                            .to_string(),
                    );
                } else if sink
                    .auto_save_error
                    .as_deref()
                    .is_some_and(|e| e.contains("Save folder"))
                {
                    sink.auto_save_error = None;
                }
            } else {
                sink.auto_save_error = None;
            }

            let first_seen = sink.last_eval_hash.is_none();
            let changed = sink.last_eval_hash != Some(sig);
            if changed {
                sink.last_eval_hash = Some(sig);
                sink.dirty = true;
                changed_sinks.push(*sink_id);

                if let Some(job) = sink.active_preview.take() {
                    self.nodes.engine.cancel_sink(*sink_id);
                    if let Some(tid) = job.task_id {
                        self.tasks.mark_cancelled(tid, None);
                    }
                }
                if let Some(job) = sink.active_save.take()
                    && let Some(tid) = job.task_id
                {
                    self.tasks.mark_cancelled(tid, None);
                }

                // Only schedule automatic evaluation when an upstream image source exists
                // (or on subsequent edits after having an image), avoiding useless noise on empty nodes.
                match classify_sink_change(
                    first_seen,
                    suppress_initial,
                    has_image_input,
                    auto_enabled,
                ) {
                    SinkChangeAction::IdleOnOpen => {
                        sink.needs_hydration = false;
                        sink.debounce_due = None;
                        sink.debounce_scheduled = false;
                        sink.dirty = false;
                        sink.eval_state = SinkEvalUiState::Idle;
                    }
                    SinkChangeAction::ScheduleHydration => {
                        sink.needs_hydration = true;
                        sink.debounce_due = None;
                        sink.debounce_scheduled = false;
                    }
                    SinkChangeAction::ScheduleEditDebounce => {
                        let delay = Duration::from_millis(auto_delay_ms as u64);
                        sink.needs_hydration = false;
                        sink.debounce_due = Some(now + delay);
                        sink.debounce_scheduled = false;
                    }
                    SinkChangeAction::StayManual => {
                        sink.needs_hydration = false;
                        sink.debounce_due = None;
                        sink.debounce_scheduled = false;
                    }
                    SinkChangeAction::ClearEmpty => {
                        sink.needs_hydration = false;
                        sink.debounce_due = None;
                        sink.debounce_scheduled = false;
                        sink.preview_image = None;
                        sink.preview_rgba = None;
                        sink.preview_encoded = None;
                        sink.ascii_output = None;
                        sink.ascii_preview_lines = None;
                        sink.preview_seq = 0;
                        sink.applied_targets.clear();
                        sink.preview_extra_channels.clear();
                        sink.has_transparency = false;
                        sink.extra_channel_names.clear();
                        sink.preview_dims = None;
                        sink.full_dims = None;
                        sink.dirty = false;
                        sink.eval_state = SinkEvalUiState::Idle;
                        if !is_ascii {
                            clear_cached_previews.push(*sink_id);
                        }
                    }
                }
            } else if sink.needs_hydration && (!auto_enabled || !has_image_input) {
                sink.needs_hydration = false;
            }

            // Reconcile connected canvas targets.
            sink.applied_targets.retain(|id, _| targets.contains(id));
            if is_ascii {
                if !targets.is_empty()
                    && sink.preview_seq > 0
                    && targets
                        .iter()
                        .any(|t| sink.applied_targets.get(t) != Some(&sink.preview_seq))
                {
                    apply_cached_ascii_targets.push(*sink_id);
                }
            } else if !targets.is_empty() {
                sink.preview_image = None;
                if let Some(locked_h) = sink_height_locked {
                    sink.saved_locked_height = Some(locked_h);
                    height_overrides.push((*sink_id, false, 108.0));
                }
                if sink.preview_seq > 0
                    && targets
                        .iter()
                        .any(|t| sink.applied_targets.get(t) != Some(&sink.preview_seq))
                {
                    apply_cached_targets.push((*sink_id, targets));
                }
            } else {
                if let Some(saved_h) = sink.saved_locked_height.take() {
                    height_overrides.push((*sink_id, true, saved_h));
                }
                if sink.preview_image.is_none()
                    && let (Some(rgba), Some((pw, ph))) =
                        (sink.preview_rgba.as_ref(), sink.preview_dims)
                {
                    sink.preview_image = upload_rgba(pw, ph, rgba);
                }
            }

            if let Some(due) = sink.debounce_due {
                if due <= now {
                    sink.debounce_due = None;
                    sink.debounce_scheduled = false;
                    due_sinks.push(*sink_id);
                } else if !sink.debounce_scheduled {
                    sink.debounce_scheduled = true;
                    let wait = due.saturating_duration_since(now);
                    soonest_delay = Some(soonest_delay.map_or(wait, |cur| cur.min(wait)));
                }
            }
        }

        for sink_id in clear_cached_previews {
            self.session.clear_output_preview(sink_id);
        }
        self.nodes.suppress_initial_eval = false;
        for (id, locked, h) in height_overrides {
            self.session.set_node_height_override(id, locked, h);
        }
        for (sink_id, targets) in apply_cached_targets {
            self.apply_sink_preview_to_targets(sink_id, &targets, None);
        }
        for sink_id in apply_cached_ascii_targets {
            self.apply_ascii_sink_to_targets(sink_id);
        }

        if let Some(wait) = soonest_delay {
            self.schedule_node_debounce_wakeup(wait, cx);
        }

        if self
            .nodes
            .output_place
            .as_ref()
            .is_some_and(|place| changed_sinks.contains(&place.sink_id))
        {
            self.cancel_output_image_place();
        }

        for sink_id in due_sinks {
            self.submit_sink_job_with_trigger(
                sink_id,
                NodeJobLane::Preview,
                SinkJobTrigger::Interactive,
                window,
                cx,
            );
        }

        let active_hydration = self
            .nodes
            .sinks
            .values()
            .filter(|s| s.active_preview.as_ref().is_some_and(|j| j.is_hydration))
            .count();
        let interactive_busy = self.nodes.sinks.values().any(|s| {
            s.active_save.is_some() || s.active_preview.as_ref().is_some_and(|j| !j.is_hydration)
        }) || self
            .nodes
            .output_place
            .as_ref()
            .is_some_and(|p| p.job.is_some());
        if !modal_active && !interactive_busy && active_hydration < MAX_CONCURRENT_HYDRATION {
            let next_hydration = select_next_hydration_sink(
                self.session.document(),
                &live_sinks,
                &self.nodes.sinks,
                &self.nodes.pins,
                self.session.isolated_group(),
                self.session.context().viewport().world_bounds(),
            );
            if let Some(sink_id) = next_hydration {
                if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
                    sink.needs_hydration = false;
                }
                self.submit_sink_job_with_trigger(
                    sink_id,
                    NodeJobLane::Preview,
                    SinkJobTrigger::Hydration,
                    window,
                    cx,
                );
            }
        }

        // 4. Promote long-running preview jobs (>= 300ms) or full-res jobs into ProcessManager.
        for (sink_id, _) in &live_sinks {
            let Some(sink) = self.nodes.sinks.get_mut(sink_id) else {
                continue;
            };
            if let Some(ref mut job) = sink.active_preview
                && job.task_id.is_none()
                && (job.force_task_manager
                    || now.duration_since(job.started_at)
                        >= Duration::from_millis(PROCESS_PROMOTION_MS))
            {
                let (progress, detail) = match &sink.eval_state {
                    SinkEvalUiState::Running { progress, stage } => {
                        (Some(*progress), Some(stage.clone()))
                    }
                    _ => (None, None),
                };
                let (tid, _) = self.tasks.start_with_icon(
                    crate::tasks::TaskStart {
                        kind: TaskKind::NodeCompute,
                        icon: "cpu",
                        title: job.title.clone(),
                        detail,
                        progress,
                        cancellable: true,
                    },
                    Arc::clone(&job.cancel_flag),
                );
                job.task_id = Some(tid);
            }
        }
        self.promote_output_place_job(now);
        self.refresh_output_place_preview();

        // 5. Keep 16ms UI poll running while worker pool has active or queued work.
        let needs_pump = self.nodes.engine.has_pending()
            || self
                .nodes
                .output_place
                .as_ref()
                .is_some_and(|place| place.job.is_some())
            || self
                .nodes
                .sinks
                .values()
                .any(SinkRuntimeState::has_active_job);
        if needs_pump {
            self.ensure_node_eval_pump(window, cx);
        }
    }

    fn schedule_node_debounce_wakeup(&self, wait: Duration, cx: &mut Context<Self>) {
        let clamped = wait.max(Duration::from_millis(10));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(clamped).await;
            let _ = this.update(cx, |_, cx| {
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_node_eval_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.nodes.pump_scheduled {
            return;
        }
        self.nodes.pump_scheduled = true;
        cx.spawn_in(window, async move |this, async_cx| {
            let mut last_heartbeat = Instant::now();
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(PUMP_INTERVAL_MS))
                    .await;
                let keep_going = this
                    .update(async_cx, |this, cx| {
                        let active = this.nodes.engine.has_pending()
                            || this
                                .nodes
                                .output_place
                                .as_ref()
                                .is_some_and(|place| place.job.is_some())
                            || this
                                .nodes
                                .sinks
                                .values()
                                .any(SinkRuntimeState::has_active_job);
                        let has_events = this.nodes.engine.has_pending_events();
                        let heartbeat_due =
                            last_heartbeat.elapsed() >= Duration::from_millis(120);
                        if has_events || !active || heartbeat_due {
                            cx.notify();
                            last_heartbeat = Instant::now();
                        }
                        if !active {
                            this.nodes.pump_scheduled = false;
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn trigger_sink_process(
        &mut self,
        sink_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
            sink.debounce_due = None;
            sink.debounce_scheduled = false;
            sink.needs_hydration = false;
        }
        self.submit_sink_job_with_trigger(
            sink_id,
            NodeJobLane::Preview,
            SinkJobTrigger::Interactive,
            window,
            cx,
        );
        cx.notify();
    }

    fn trigger_sink_full_save(
        &mut self,
        sink_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.submit_sink_job(sink_id, NodeJobLane::FullSave, window, cx);
    }

    pub(crate) fn trigger_sink_save(
        &mut self,
        sink_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::Node(node)) = self.session.document().object_payload(sink_id) else {
            return;
        };
        let NodeParams::ImageOutput(settings) = &node.params else {
            return;
        };
        if self
            .session
            .document()
            .effective_input(sink_id, SocketKey::IMAGE)
            .is_none()
        {
            return;
        }
        let has_valid_path = settings
            .auto_save_path
            .as_deref()
            .is_some_and(|p| resolve_auto_save_path(p, self.doc_io.path.as_deref()).1);
        if has_valid_path {
            self.trigger_sink_full_save(sink_id, window, cx);
            cx.notify();
        } else {
            self.prompt_output_save_path_inner(sink_id, true, window, cx);
        }
    }

    pub(super) fn submit_sink_job(
        &mut self,
        sink_id: ObjectId,
        lane: NodeJobLane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.submit_sink_job_with_trigger(sink_id, lane, SinkJobTrigger::Interactive, window, cx);
    }

    pub(super) fn submit_sink_job_with_trigger(
        &mut self,
        sink_id: ObjectId,
        lane: NodeJobLane,
        trigger: SinkJobTrigger,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let allow_auto_save = trigger == SinkJobTrigger::Interactive;
        let is_hydration = trigger == SinkJobTrigger::Hydration;
        let Some(Payload::Node(node)) = self.session.document().object_payload(sink_id) else {
            return;
        };
        let is_ascii = matches!(node.params, NodeParams::ImageToAscii(_));
        let image_settings = match &node.params {
            NodeParams::ImageOutput(settings) => Some(settings.clone()),
            NodeParams::ImageToAscii(_) => None,
            _ => return,
        };
        if self
            .session
            .document()
            .effective_input(sink_id, SocketKey::IMAGE)
            .is_none()
        {
            let sink = self.nodes.sinks.entry(sink_id).or_default();
            sink.preview_image = None;
            sink.preview_rgba = None;
            sink.preview_encoded = None;
            sink.ascii_output = None;
            sink.ascii_preview_lines = None;
            sink.preview_seq = 0;
            sink.applied_targets.clear();
            sink.preview_extra_channels.clear();
            sink.has_transparency = false;
            sink.extra_channel_names.clear();
            sink.preview_dims = None;
            sink.full_dims = None;
            sink.dirty = false;
            sink.eval_state = SinkEvalUiState::Idle;
            return;
        }

        let (resolution, save_path, force_task_manager, save_format, has_image_targets) =
            if is_ascii {
                (
                    EvalResolution::Preview(duckx_core::PreviewResolution::LongEdge(512)),
                    None,
                    false,
                    OutputImageFormat::default(),
                    false,
                )
            } else {
                let settings = image_settings.as_ref().unwrap();
                let named = self.session.document().output_file_name(sink_id);
                let (res, path, force_tm) = match lane {
                    NodeJobLane::Preview => {
                        let mut direct_save = None;
                        if allow_auto_save
                            && settings.preview.is_full_res()
                            && settings.auto_save_enabled
                            && let Some(ref stored) = settings.auto_save_path
                        {
                            let (resolved, ok) =
                                resolve_auto_save_path(stored, self.doc_io.path.as_deref());
                            if ok {
                                direct_save = Some(match named {
                                    Some(ref n) => OutputSettings::path_with_file_name(&resolved, n),
                                    None => resolved,
                                });
                            }
                        }
                        (
                            EvalResolution::Preview(settings.preview),
                            direct_save,
                            !is_hydration && settings.preview.is_full_res(),
                        )
                    }
                    NodeJobLane::FullSave => {
                        let Some(ref stored) = settings.auto_save_path else {
                            return;
                        };
                        let (resolved, ok) =
                            resolve_auto_save_path(stored, self.doc_io.path.as_deref());
                        if !ok {
                            let sink = self.nodes.sinks.entry(sink_id).or_default();
                            sink.auto_save_error = Some(
                                "Save folder does not exist (directories are not created automatically)."
                                    .to_string(),
                            );
                            return;
                        }
                        let resolved = match named {
                            Some(ref n) => OutputSettings::path_with_file_name(&resolved, n),
                            None => resolved,
                        };
                        (EvalResolution::Full, Some(resolved), true)
                    }
                    NodeJobLane::Place => (EvalResolution::Full, None, false),
                };
                let has_targets = lane == NodeJobLane::Preview
                    && !self
                        .session
                        .document()
                        .connected_image_preview_targets(sink_id)
                        .is_empty();
                (res, path, force_tm, settings.format, has_targets)
            };

        let images = &self.images;
        let bundled_fonts = super::rasterize::collect_bundled_fonts(cx);
        let Some(snapshot) = NodeEvalSnapshot::capture_with_fonts(
            self.session.document(),
            sink_id,
            resolution,
            save_path,
            |asset| images.decoded(asset).cloned(),
            bundled_fonts,
        )
        .map(|snap| {
            snap.with_save_format(save_format)
                .with_encode_asset(has_image_targets)
                .with_encode_preview_cache(
                    !is_ascii && lane == NodeJobLane::Preview && !has_image_targets,
                )
        }) else {
            if lane != NodeJobLane::Place {
                let sink = self.nodes.sinks.entry(sink_id).or_default();
                sink.eval_state =
                    SinkEvalUiState::Error("Missing upstream image source".to_string());
            }
            return;
        };

        let title = match lane {
            NodeJobLane::Preview => sink_display_title(self.session.document(), sink_id),
            NodeJobLane::FullSave => {
                format!(
                    "Save {}",
                    sink_display_title(self.session.document(), sink_id)
                )
            }
            NodeJobLane::Place => {
                format!(
                    "Place {}",
                    sink_display_title(self.session.document(), sink_id)
                )
            }
        };

        let priority = if is_hydration {
            NodeJobPriority::Hydration
        } else {
            NodeJobPriority::Interactive
        };
        let (job_id, cancel_flag) = self
            .nodes
            .engine
            .submit_with_priority(lane, priority, snapshot);
        let task_id = if force_task_manager {
            Some(
                self.tasks
                    .start_with_icon(
                        crate::tasks::TaskStart {
                            kind: TaskKind::NodeCompute,
                            icon: "cpu",
                            title: title.clone(),
                            detail: None,
                            progress: None,
                            cancellable: true,
                        },
                        Arc::clone(&cancel_flag),
                    )
                    .0,
            )
        } else {
            None
        };

        let signature = upstream_eval_signature(self.session.document(), sink_id);
        let active_job = ActiveSinkJob {
            job_id,
            signature,
            started_at: Instant::now(),
            task_id,
            title,
            force_task_manager,
            allow_auto_save,
            is_hydration,
            cancel_flag,
        };
        if lane == NodeJobLane::Place {
            self.attach_output_place_job(active_job);
        } else {
            let sink = self.nodes.sinks.entry(sink_id).or_default();
            match lane {
                NodeJobLane::Preview => {
                    if let Some(old) = sink.active_preview.replace(active_job)
                        && let Some(old_tid) = old.task_id
                    {
                        self.tasks.mark_cancelled(old_tid, None);
                    }
                    sink.eval_state = SinkEvalUiState::Queued;
                }
                NodeJobLane::FullSave => {
                    if let Some(old) = sink.active_save.replace(active_job)
                        && let Some(old_tid) = old.task_id
                    {
                        self.tasks.mark_cancelled(old_tid, None);
                    }
                }
                NodeJobLane::Place => {}
            }
        }
        self.ensure_node_eval_pump(window, cx);
    }

    fn sync_create_outline_nodes(&mut self, bundled_fonts: &[duckx_render::RasterTextFont]) {
        let mut outline_nodes: Vec<(ObjectId, bool)> = Vec::new();
        for (id, obj) in self.session.document().iter_objects() {
            if let Some(Payload::Node(node)) = self.session.document().payload_ref(obj.payload())
                && let NodeParams::CreateOutline { split_by_color } = node.params
            {
                outline_nodes.push((id, split_by_color));
            }
        }
        let live_ids: HashSet<ObjectId> = outline_nodes.iter().map(|(id, _)| *id).collect();
        self.nodes
            .outline_cache
            .retain(|id, _| live_ids.contains(id));
        self.nodes
            .outline_status
            .retain(|id, _| live_ids.contains(id));
        self.nodes
            .outline_target_ref_font_size
            .retain(|(nid, _), _| live_ids.contains(nid));

        for (node_id, split_by_color) in outline_nodes {
            let (source, path_targets, svg_targets, text_targets, bg_targets) = {
                let doc = self.session.document();
                (
                    doc.connected_text_source(node_id),
                    doc.connected_path_targets(node_id),
                    doc.connected_svg_targets(node_id),
                    doc.connected_outline_text_targets(node_id),
                    doc.connected_outline_background_targets(node_id),
                )
            };
            self.nodes
                .outline_target_ref_font_size
                .retain(|&(nid, tid), _| {
                    nid != node_id || text_targets.contains(&tid) || path_targets.contains(&tid)
                });
            let mut hasher = DefaultHasher::new();
            node_id.hash(&mut hasher);
            split_by_color.hash(&mut hasher);
            path_targets.hash(&mut hasher);
            svg_targets.hash(&mut hasher);
            text_targets.hash(&mut hasher);
            bg_targets.hash(&mut hasher);
            if let Some((_, conn)) = self
                .session
                .document()
                .connection_to_input(node_id, SocketKey::TEXT)
            {
                hash_fill_stroke_chain(
                    self.session.document(),
                    conn.from_object,
                    &mut hasher,
                    &mut HashSet::new(),
                );
            }
            if let Some((src_id, ref src_text)) = source {
                true.hash(&mut hasher);
                src_id.hash(&mut hasher);
                self.session
                    .document()
                    .object(src_id)
                    .map(|o| o.generation())
                    .hash(&mut hasher);
                src_text.content.hash(&mut hasher);
                src_text.width.to_bits().hash(&mut hasher);
                src_text.height.to_bits().hash(&mut hasher);
                src_text.font_family.hash(&mut hasher);
                src_text.font_size.to_bits().hash(&mut hasher);
                src_text.line_height.to_bits().hash(&mut hasher);
                src_text.letter_spacing.to_bits().hash(&mut hasher);
                src_text.kerning.hash(&mut hasher);
                src_text.weight.to_bits().hash(&mut hasher);
                src_text.italic.hash(&mut hasher);
                src_text.strikethrough.hash(&mut hasher);
                src_text.align.as_str().hash(&mut hasher);
                src_text.padding.to_bits().hash(&mut hasher);
                for c in [
                    src_text.fill.r,
                    src_text.fill.g,
                    src_text.fill.b,
                    src_text.fill.a,
                    src_text.stroke.r,
                    src_text.stroke.g,
                    src_text.stroke.b,
                    src_text.stroke.a,
                    src_text.stroke_width,
                    src_text.border_dash_length,
                    src_text.border_dash_gap,
                    src_text.corner_radius,
                ] {
                    c.to_bits().hash(&mut hasher);
                }
                src_text.border_dashed.hash(&mut hasher);
            } else {
                false.hash(&mut hasher);
            }
            let fp = hasher.finish();
            if self.nodes.outline_cache.get(&node_id) == Some(&fp) {
                continue;
            }
            self.nodes.outline_cache.insert(node_id, fp);

            let Some((_, src_text)) = source else {
                self.nodes
                    .outline_status
                    .insert(node_id, "Connect a Text source".to_string());
                continue;
            };

            let effective_split = split_by_color && (path_targets.len() > 1 || text_targets.len() > 1);
            match text_to_vector_local_with_options(
                &src_text,
                UI_FONT_FAMILY,
                bundled_fonts,
                effective_split,
                true,
            ) {
                Ok(imported) => {
                    let total_contours: usize = imported
                        .items
                        .iter()
                        .map(|(_, p, _)| p.geometry.subpaths.len())
                        .sum();
                    let has_bg = imported
                        .items
                        .first()
                        .is_some_and(|(name, _, _)| name == "Text Background");
                    let glyph_items = if has_bg {
                        &imported.items[1..]
                    } else {
                        &imported.items[..]
                    };

                    // `Path` output -> SVG objects get full multi-color background + text SVG.
                    if !svg_targets.is_empty() {
                        let svg_pairs: Vec<(duckx_core::VectorPath, Transform2D)> = imported
                            .items
                            .iter()
                            .map(|(_, p, t)| (p.clone(), *t))
                            .collect();
                        let out = vector_paths_to_svg_output(&svg_pairs);
                        let svg_w = out.width.abs().max(1.0);
                        let svg_h = out.height.abs().max(1.0);
                        for svg_id in &svg_targets {
                            self.session.overwrite_svg_bytes_from_node(
                                *svg_id,
                                out.svg.as_bytes(),
                                svg_w,
                                svg_h,
                            );
                        }
                    }

                    // `Text` output -> glyph outline paths only (always preserve target style & em-scale).
                    if !text_targets.is_empty() && !glyph_items.is_empty() {
                        for (idx, target_id) in text_targets.iter().enumerate() {
                            if let Some((_, path, _)) =
                                glyph_items.get(idx).or_else(|| glyph_items.last())
                            {
                                let mut next = path.clone();
                                next.shift_to_origin();
                                let mut ref_fs = self
                                    .nodes
                                    .outline_target_ref_font_size
                                    .get(&(node_id, *target_id))
                                    .copied();
                                self.session.overwrite_outline_path_geometry_from_node(
                                    *target_id,
                                    next.geometry,
                                    src_text.font_size,
                                    &mut ref_fs,
                                );
                                if let Some(fs) = ref_fs {
                                    self.nodes
                                        .outline_target_ref_font_size
                                        .insert((node_id, *target_id), fs);
                                }
                            }
                        }
                    }

                    // `Background` output -> text box fill + border path only (always preserve target style).
                    if !bg_targets.is_empty()
                        && let Some(bg) = text_background_path(&src_text)
                    {
                        for target_id in &bg_targets {
                            let mut next = bg.clone();
                            next.shift_to_origin();
                            self.session
                                .overwrite_path_geometry_from_node(*target_id, next.geometry);
                        }
                    }

                    // `Path` output -> Path objects receive glyphs (or bg if empty text), always preserving target style.
                    if !path_targets.is_empty() {
                        let assigned = if path_targets.len() == 1
                            && has_bg
                            && !glyph_items.is_empty()
                        {
                            glyph_items
                        } else {
                            &imported.items[..]
                        };
                        for (idx, target_id) in path_targets.iter().enumerate() {
                            if let Some((name, path, _)) =
                                assigned.get(idx).or_else(|| assigned.last())
                            {
                                let mut next = path.clone();
                                next.shift_to_origin();
                                if name == "Text Background" {
                                    self.session.overwrite_path_geometry_from_node(
                                        *target_id,
                                        next.geometry,
                                    );
                                } else {
                                    let mut ref_fs = self
                                        .nodes
                                        .outline_target_ref_font_size
                                        .get(&(node_id, *target_id))
                                        .copied();
                                    self.session.overwrite_outline_path_geometry_from_node(
                                        *target_id,
                                        next.geometry,
                                        src_text.font_size,
                                        &mut ref_fs,
                                    );
                                    if let Some(fs) = ref_fs {
                                        self.nodes
                                            .outline_target_ref_font_size
                                            .insert((node_id, *target_id), fs);
                                    }
                                }
                            }
                        }
                    }

                    let total_targets =
                        svg_targets.len() + text_targets.len() + bg_targets.len() + path_targets.len();
                    let status = if total_targets == 0 {
                        format!("{total_contours} contour(s)")
                    } else if !svg_targets.is_empty() {
                        format!("{total_contours} contour(s) → {} svg", svg_targets.len())
                    } else {
                        format!("{total_contours} contour(s) → {total_targets} path(s)")
                    };
                    self.nodes.outline_status.insert(node_id, status);
                }
                Err(err) => {
                    self.nodes.outline_status.insert(node_id, err);
                }
            }
        }
    }

    fn sync_fill_stroke_nodes(&mut self, bundled_fonts: &[duckx_render::RasterTextFont]) {
        let mut nodes: Vec<ObjectId> = Vec::new();
        for (id, obj) in self.session.document().iter_objects() {
            if let Some(Payload::Node(node)) = self.session.document().payload_ref(obj.payload())
                && matches!(node.params, NodeParams::FillStroke { .. })
            {
                nodes.push(id);
            }
        }
        let live_ids: HashSet<ObjectId> = nodes.iter().copied().collect();
        self.nodes
            .fill_stroke_cache
            .retain(|id, _| live_ids.contains(id));
        self.nodes
            .fill_stroke_status
            .retain(|id, _| live_ids.contains(id));

        for node_id in nodes {
            let targets = self.session.document().connected_path_targets(node_id);
            let mut hasher = DefaultHasher::new();
            node_id.hash(&mut hasher);
            targets.hash(&mut hasher);
            hash_fill_stroke_chain(
                self.session.document(),
                node_id,
                &mut hasher,
                &mut HashSet::new(),
            );
            let fp = hasher.finish();
            if self.nodes.fill_stroke_cache.get(&node_id) == Some(&fp) {
                continue;
            }
            self.nodes.fill_stroke_cache.insert(node_id, fp);

            match styled_path_from_fill_stroke(
                self.session.document(),
                node_id,
                UI_FONT_FAMILY,
                bundled_fonts,
            ) {
                Ok(path) => {
                    let contours = path.contour_count();
                    for target_id in &targets {
                        self.session
                            .overwrite_styled_path_from_node(*target_id, path.clone());
                    }
                    let status = if targets.is_empty() {
                        format!("{contours} contour(s)")
                    } else {
                        format!("{contours} contour(s) → {} path(s)", targets.len())
                    };
                    self.nodes.fill_stroke_status.insert(node_id, status);
                }
                Err(err) => {
                    self.nodes.fill_stroke_status.insert(node_id, err);
                }
            }
        }
    }

    fn sync_driven_text_targets(&mut self) {
        let editing_id = self.inline_edit.target.as_ref().map(|t| t.object_id());
        let updates: Vec<(ObjectId, String)> = {
            let doc = self.session.document();
            let mut out = Vec::new();
            for (id, obj) in doc.iter_objects() {
                if editing_id == Some(id) {
                    continue;
                }
                let is_text_target = matches!(
                    doc.payload_ref(obj.payload()),
                    Some(Payload::Text(_) | Payload::Markdown(_) | Payload::CodeBlock(_))
                );
                if !is_text_target {
                    continue;
                }
                let Some((from_obj, from_sock)) = doc.effective_input(id, SocketKey::TEXT) else {
                    continue;
                };
                // ImageToAscii updates wired targets asynchronously when its worker completes.
                if let Some(Payload::Node(src_node)) = doc.object_payload(from_obj)
                    && src_node.kind() == NodeKind::ImageToAscii
                {
                    continue;
                }
                let Some(val) = doc.eval_lightweight_output(from_obj, from_sock) else {
                    continue;
                };
                let next_text = match val {
                    duckx_core::ScalarValue::Text(s) => s,
                    other => other.format_compact(),
                };
                out.push((id, next_text));
            }
            out
        };
        for (target_id, text) in updates {
            let _ = self.session.overwrite_text_from_node(target_id, &text);
        }
    }

    fn apply_ascii_sink_to_targets(&mut self, sink_id: ObjectId) {
        let (seq, ascii_out) = {
            let Some(sink) = self.nodes.sinks.get(&sink_id) else {
                return;
            };
            let Some(out) = sink.ascii_output.clone() else {
                return;
            };
            (sink.preview_seq, out)
        };
        let (ascii_targets, text_targets) = {
            let doc = self.session.document();
            (
                doc.connected_ascii_targets(sink_id),
                doc.connected_text_targets(sink_id),
            )
        };
        if ascii_targets.is_empty() && text_targets.is_empty() {
            return;
        }
        for &target_id in &ascii_targets {
            let _ = self.session.overwrite_ascii_grid_from_node(
                target_id,
                ascii_out.width,
                ascii_out.height,
                &ascii_out.cells,
                ascii_out.resize_board,
            );
            if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
                sink.applied_targets.insert(target_id, seq);
            }
        }
        if !text_targets.is_empty() {
            let plain = ascii_out.to_plain_text();
            for &target_id in &text_targets {
                let _ = self.session.overwrite_text_from_node(target_id, &plain);
                if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
                    sink.applied_targets.insert(target_id, seq);
                }
            }
        }
    }

    fn apply_sink_preview_to_targets(
        &mut self,
        sink_id: ObjectId,
        targets: &[ObjectId],
        fresh: Option<(DecodedImage, Option<Arc<RenderImage>>)>,
    ) {
        if targets.is_empty() {
            return;
        }
        let (fresh_decoded, mut gpu_opt) = match fresh {
            Some((decoded, gpu)) => (Some(decoded), gpu),
            None => (None, None),
        };
        let (seq, encoded_bytes, decoded_opt) = {
            let Some(sink) = self.nodes.sinks.get_mut(&sink_id) else {
                return;
            };
            let decoded = fresh_decoded.or_else(|| {
                let (pw, ph) = sink.preview_dims?;
                let rgba = sink.preview_rgba.as_ref()?;
                Some(DecodedImage {
                    width: pw,
                    height: ph,
                    rgba: Arc::clone(rgba),
                    extra_channels: sink.preview_extra_channels.clone(),
                })
            });
            let encoded = if let Some(cached) = sink.preview_encoded.clone() {
                cached
            } else {
                let Some(ref img) = decoded else {
                    return;
                };
                let Ok(bytes) = duckx_render::encode_decoded_asset(img) else {
                    return;
                };
                let arc: Arc<[u8]> = Arc::from(bytes);
                sink.preview_encoded = Some(Arc::clone(&arc));
                arc
            };
            (sink.preview_seq, encoded, decoded)
        };

        for &target_id in targets {
            let _ = self
                .session
                .overwrite_image_bytes_from_node(target_id, &encoded_bytes);
            if let Some(Payload::Image(img)) = self.session.document().object_payload(target_id)
                && !self.images.is_uploaded(img.asset)
                && let Some(ref dec) = decoded_opt
            {
                if gpu_opt.is_none() {
                    gpu_opt = upload_rgba(dec.width, dec.height, &dec.rgba);
                }
                if let Some(ref gpu) = gpu_opt {
                    self.images
                        .insert_ready(img.asset, dec.clone(), Arc::clone(gpu));
                }
            }
            if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
                sink.applied_targets.insert(target_id, seq);
            }
        }
    }

    /// Stops any active job for the Process Manager `task_id`, cancels the sink in the worker pool,
    /// AND turns `auto_enabled = false` via `Session::exec(SetNode)` so UI stays authoritative.
    pub(crate) fn cancel_node_task(&mut self, task_id: TaskId, cx: &mut Context<Self>) -> bool {
        if self
            .nodes
            .output_place
            .as_ref()
            .and_then(|place| place.job.as_ref())
            .and_then(|job| job.task_id)
            == Some(task_id)
        {
            self.cancel_output_image_place();
            cx.notify();
            return true;
        }
        let mut target_sink: Option<ObjectId> = None;
        for (&sink_id, sink) in &self.nodes.sinks {
            if sink.active_preview.as_ref().and_then(|j| j.task_id) == Some(task_id)
                || sink.active_save.as_ref().and_then(|j| j.task_id) == Some(task_id)
            {
                target_sink = Some(sink_id);
                break;
            }
        }
        let Some(sink_id) = target_sink else {
            return false;
        };
        self.cancel_node_sink_and_disable_auto(sink_id, cx);
        true
    }

    pub(crate) fn cancel_node_sink_and_disable_auto(
        &mut self,
        sink_id: ObjectId,
        cx: &mut Context<Self>,
    ) {
        self.nodes.engine.cancel_sink(sink_id);
        if let Some(sink) = self.nodes.sinks.get_mut(&sink_id) {
            sink.debounce_due = None;
            sink.debounce_scheduled = false;
            sink.dirty = true;
            sink.eval_state = SinkEvalUiState::Cancelled;
            if let Some(job) = sink.active_preview.take()
                && let Some(tid) = job.task_id
            {
                self.tasks
                    .mark_cancelled(tid, Some("Stopped (Auto disabled)".to_string()));
            }
            if let Some(job) = sink.active_save.take()
                && let Some(tid) = job.task_id
            {
                self.tasks
                    .mark_cancelled(tid, Some("Stopped (Auto disabled)".to_string()));
            }
        }
        if let Some(Payload::Node(mut node)) = self.session.document().object_payload(sink_id)
            && let NodeParams::ImageOutput(ref mut settings) = node.params
            && settings.auto_enabled
        {
            settings.auto_enabled = false;
            let _ = self.session.exec(SetNode {
                id: sink_id,
                node,
                coalesce: false,
            });
        }
        cx.notify();
    }

    pub(crate) fn remove_node_custom_channel(
        &mut self,
        id: ObjectId,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if self
            .session
            .exec(RemoveCustomChannel { id, index })
            .is_done()
        {
            cx.notify();
        }
    }

    pub(crate) fn remove_node_blend_layer(
        &mut self,
        id: ObjectId,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if self.session.exec(RemoveBlendLayer { id, index }).is_done() {
            cx.notify();
        }
    }

    pub(crate) fn reorder_node_blend_layer(
        &mut self,
        id: ObjectId,
        from_index: usize,
        to_index: usize,
        cx: &mut Context<Self>,
    ) {
        if self
            .session
            .exec(ReorderBlendLayer {
                id,
                from_index,
                to_index,
            })
            .is_done()
        {
            cx.notify();
        }
    }

    pub(crate) fn set_node_params(
        &mut self,
        id: ObjectId,
        params: NodeParams,
        coalesce: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::Node(mut node)) = self.session.document().object_payload(id) else {
            return;
        };
        if node.params == params {
            return;
        }
        node.params = params;
        self.nodes.node_errors.remove(&id);
        let _ = self.session.exec(SetNode { id, node, coalesce });
        cx.notify();
    }

    fn clear_upstream_node_errors(&mut self, sink_id: ObjectId) {
        if self.nodes.node_errors.is_empty() {
            return;
        }
        let doc = self.session.document();
        let mut stack = vec![sink_id];
        let mut visited = std::collections::HashSet::new();
        while let Some(cur) = stack.pop() {
            if !visited.insert(cur) {
                continue;
            }
            self.nodes.node_errors.remove(&cur);
            for def in doc.object_sockets(cur).iter() {
                if def.dir != SocketDir::In {
                    continue;
                }
                if let Some((_, conn)) = doc.connection_to_input(cur, def.key) {
                    stack.push(conn.from_object);
                }
            }
        }
    }

    /// Live slider or color drag. One history step on release via [`Self::confirm_node_param_gesture`].
    ///
    /// A change that arrives with the button up (typed commit) is one [`SetNode`] instead.
    pub(crate) fn preview_node_params(
        &mut self,
        id: ObjectId,
        params: NodeParams,
        cx: &mut Context<Self>,
    ) {
        if !primary_pointer_held() {
            if cfg!(windows) {
                self.commit_node_params(id, params, cx);
            } else {
                self.set_node_params(id, params, true, cx);
            }
            return;
        }
        let Some(Payload::Node(mut node)) = self.session.document().object_payload(id) else {
            return;
        };
        if node.params == params {
            return;
        }
        node.params = params;
        let payload = Payload::Node(node);
        let editing_this =
            self.session
                .modal_payload_baseline()
                .is_some_and(|(modal_id, baseline)| {
                    modal_id == id && matches!(baseline, Payload::Node(_))
                });
        if !editing_this
            && (self.session.active_modal().is_some()
                || !self
                    .session
                    .invoke_payload_edit(id, CommittedEdit::Node)
                    .is_done())
        {
            return;
        }
        let _ = self.session.modal_update_payload(payload);
        cx.notify();
    }

    /// One [`SetNode`] for a selector, toggle, or typed number.
    pub(crate) fn commit_node_params(
        &mut self,
        id: ObjectId,
        params: NodeParams,
        cx: &mut Context<Self>,
    ) {
        self.confirm_node_param_gesture(cx);
        self.set_node_params(id, params, false, cx);
    }

    /// Records the open node-parameter drag as one undo step.
    pub(crate) fn confirm_node_param_gesture(&mut self, cx: &mut Context<Self>) {
        let open = self.session.active_modal() == Some(ModalKind::PayloadEdit)
            && self
                .session
                .modal_payload_baseline()
                .is_some_and(|(_, payload)| matches!(payload, Payload::Node(_)));
        if !open {
            return;
        }
        let _ = self.session.modal_confirm();
        cx.notify();
    }

    pub(crate) fn open_node_param_context_menu(
        &mut self,
        obj_id: ObjectId,
        event: gpui_duckx::NodeFieldContextMenu,
        stage_local: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some()
            || self.nodes.output_place.is_some()
            || self.nodes.wire_duplicate.is_some()
        {
            return;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        let closed_existing = self.menu.take().is_some()
            || self.styles.preset_context_menu.take().is_some()
            || self.nodes.output_popover.take().is_some()
            || self.nodes.color_ramp_tools_popover.take().is_some()
            || self.nodes.model_info_popover.take().is_some()
            || self.nodes.param_context_menu.take().is_some();
        self.nodes.flow.cancel();

        let doc = self.session.document();
        let target = if event.driven
            && let Some(sk) = event.socket_key.as_deref().and_then(SocketKey::intern)
            && doc.connection_to_input(obj_id, sk).is_some()
        {
            Some(NodeParamMenuTarget::Disconnect { socket: sk })
        } else if let Some(Payload::Node(node)) = doc.object_payload(obj_id)
            && node.params.can_reset_param(event.key.as_ref())
        {
            Some(NodeParamMenuTarget::ResetParam {
                key: event.key.to_string(),
            })
        } else {
            None
        };

        let Some(target) = target else {
            if closed_existing {
                cx.notify();
            }
            return;
        };
        self.nodes.param_context_menu = Some(NodeParamContextMenu {
            object_id: obj_id,
            target,
            position: stage_local,
        });
        cx.notify();
    }

    pub(crate) fn reset_node_param(&mut self, id: ObjectId, key: &str, cx: &mut Context<Self>) {
        let Some(Payload::Node(node)) = self.session.document().object_payload(id) else {
            return;
        };
        let mut params = node.params;
        if params.reset_param(key) {
            self.set_node_params(id, params, false, cx);
        }
    }

    pub(crate) fn reset_all_undriven_node_params(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        let doc = self.session.document();
        let Some(Payload::Node(node)) = doc.object_payload(id) else {
            return;
        };
        let mut params = node.params;
        if params.reset_undriven_params(|sk| doc.connection_to_input(id, sk).is_some()) {
            self.set_node_params(id, params, false, cx);
        }
    }

    pub(crate) fn toggle_node_collapsed(
        &mut self,
        id: ObjectId,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::Node(mut node)) = self.session.document().object_payload(id) else {
            return;
        };
        if node.collapsed == collapsed {
            return;
        }
        node.collapsed = collapsed;
        let _ = self.session.exec(SetNode {
            id,
            node,
            coalesce: false,
        });
        cx.notify();
    }

    pub(crate) fn set_node_math_op(&mut self, id: ObjectId, op: MathOp, cx: &mut Context<Self>) {
        let Some(Payload::Node(node)) = self.session.document().object_payload(id) else {
            return;
        };
        if let NodeParams::Math { a, b, c, clamp, .. } = node.params {
            self.set_node_params(
                id,
                NodeParams::Math {
                    op,
                    a,
                    b,
                    c,
                    clamp,
                },
                false,
                cx,
            );
        }
    }

    pub(crate) fn isolated_node_group(&self) -> Option<ObjectId> {
        self.session
            .isolated_group()
            .filter(|id| is_node_group(self.session.document(), *id))
    }

    pub(crate) fn toggle_group_exposure(
        &mut self,
        member: ObjectId,
        socket: SocketKey,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = nearest_node_group_parent(self.session.document(), member) else {
            return;
        };
        let Some(params) = self
            .session
            .document()
            .toggled_group_params(group, member, socket)
        else {
            return;
        };
        self.set_node_params(group, params, false, cx);
    }

    pub(crate) fn place_node_at(
        &mut self,
        kind: NodeKind,
        world_center: Vec2,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ObjectId> {
        let (node, title) = if kind == NodeKind::Custom
            && let Some(custom) = self.nodes.pending_custom_node.take()
        {
            let title = if custom.title.trim().is_empty() {
                custom.type_id.clone()
            } else {
                custom.title.clone()
            };
            let mut n = NodePayload::new(NodeKind::Custom);
            n.params = NodeParams::Custom(custom);
            (n, title)
        } else {
            (NodePayload::new(kind), kind.default_title().to_string())
        };
        let translation = Vec2::new(
            world_center.x - node.width * 0.5,
            world_center.y - node.height * 0.5,
        );
        let OpResult::Done(id) = self.session.exec(AddObject {
            name: title,
            object: NewObject::Node(node),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: self.isolated_node_group(),
        }) else {
            return None;
        };
        self.session.select_only(id);
        self.nodes.hovered_wire = None;
        // Return Node tool to Idle (keep ToolKind::Node active) so user can pick another node or wire.
        self.nodes.tool_mode = NodeToolMode::Idle;
        self.nodes.open_category = None;
        self.nodes.open_subcategory = None;
        self.nodes.addons_menu_open = false;
        cx.notify();
        Some(id)
    }

    pub(crate) fn handle_node_tool_pointer(
        &mut self,
        pointer: CanvasPointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hit_id = pointer.hit.as_deref().and_then(parse_object_key);
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        let world = self.session.context().viewport().screen_to_world(screen);
        match self.nodes.tool_mode {
            NodeToolMode::Idle => {
                self.nodes.open_category = None;
                self.nodes.open_subcategory = None;
                self.nodes.addons_menu_open = false;
                let alt_down = pointer.alt || window.modifiers().alt;
                if self.try_gradient_or_picker_select_down(screen, alt_down, window, cx) {
                    return;
                }
                // Left click selects or marquees. Slash-cutting wires is a right-drag.
                self.begin_select(pointer, window, cx);
            }
            NodeToolMode::GetSocket => {
                self.nodes.open_category = None;
                self.nodes.open_subcategory = None;
                self.nodes.addons_menu_open = false;
                if let Some(id) = hit_id {
                    self.open_output_picker(id, Some(pointer.position), cx);
                } else {
                    self.nodes.flow.cancel();
                    cx.notify();
                }
            }
            NodeToolMode::Place(kind) => {
                self.nodes.open_category = None;
                self.nodes.open_subcategory = None;
                self.nodes.addons_menu_open = false;
                if let Some(id) = hit_id {
                    self.nodes.tool_mode = NodeToolMode::Idle;
                    self.session.select_only(id);
                    cx.notify();
                } else if kind == NodeKind::Reroute
                    && self.themes.show_node_wires
                    && self.session.document().connection_count() > 0
                {
                    self.nodes.wire_cut = Some(gpui_duckx::NodeWireCut::new(pointer.position));
                    self.nodes.hovered_wire = None;
                    self.drag = Some(Drag::WireCut {
                        button: gpui_duckx::PointerButton::Primary,
                        mode: WireSlashMode::Reroute,
                        start_pointer: pointer,
                    });
                    self.ensure_drag_poll(window, cx);
                    cx.notify();
                } else if let Some(cid) = self.hit_test_wire(screen) {
                    // Drop the armed node onto the wire. Compatible sockets
                    // reconnect; otherwise the wire falls off.
                    if self.place_node_on_wire(kind, world, cid, cx).is_none() {
                        self.place_node_at(kind, world, window, cx);
                    }
                } else {
                    self.place_node_at(kind, world, window, cx);
                }
            }
        }
    }

    /// Opens the output socket picker for `object_id`.
    ///
    /// `cursor` is the stage-local click. `None` anchors the menu beside the object.
    pub(crate) fn open_output_picker(
        &mut self,
        object_id: ObjectId,
        cursor: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        if self.session.document().is_reroute(object_id) {
            let start_pt = cursor
                .map(|p| Vec2::new(p.x.as_f32(), p.y.as_f32()))
                .or(self.last_cursor_screen)
                .or_else(|| {
                    object_screen_bounds(
                        self.session.document(),
                        self.session.context().viewport(),
                        object_id,
                    )
                    .map(|b| {
                        Vec2::new(
                            b.right().as_f32(),
                            (b.top() + b.size.height * 0.5).as_f32(),
                        )
                    })
                })
                .unwrap_or(Vec2::ZERO);
            self.start_carrying_wire(object_id, SocketKey::OUTPUT, start_pt, cx);
            return;
        }
        let has_outputs = self
            .session
            .document()
            .object_sockets(object_id)
            .iter()
            .any(|def| def.dir == SocketDir::Out);
        if !has_outputs {
            self.nodes.flow.cancel();
            self.show_toast(
                SnackbarKind::Warning,
                "This object has no exposed output sockets.",
                cx,
            );
            return;
        }
        self.nodes.output_popover = None;
        self.nodes.model_info_popover = None;
        self.nodes.wire_cut = None;
        self.nodes.hovered_wire = None;
        self.nodes.picker_cursor = cursor;
        self.nodes.flow.open_output(object_id);
        cx.notify();
    }

    pub(crate) fn start_carrying_wire(
        &mut self,
        source_obj: ObjectId,
        out_key: SocketKey,
        cursor_screen: Vec2,
        cx: &mut Context<Self>,
    ) {
        let Some(def) = self
            .session
            .document()
            .get_socket(source_obj, out_key, SocketDir::Out)
        else {
            return;
        };
        self.nodes.output_popover = None;
        self.nodes.model_info_popover = None;
        self.nodes.wire_cut = None;
        self.nodes.hovered_wire = None;
        let out_label = socket_display_label(self.session.document(), source_obj, out_key);
        self.nodes.flow.start_carrying(
            source_obj,
            out_key.as_str(),
            out_label,
            socket_type_to_ui(def.ty),
            point(px(cursor_screen.x), px(cursor_screen.y)),
        );
        cx.notify();
    }

    /// Handles clicking an object while carrying a wire (`CarryingWire` -> `PickingInput` or cancel).
    pub(crate) fn handle_carrying_wire_click_object(
        &mut self,
        target_obj: ObjectId,
        cx: &mut Context<Self>,
    ) -> bool {
        self.nodes.place_picker = None;
        if self.session.document().is_reroute(target_obj) {
            if let Some((source, _, _)) = self.nodes.flow.pending_source() {
                if source == target_obj {
                    self.nodes.flow.cancel();
                    self.nodes.wire_cut = None;
                    self.nodes.hovered_wire = None;
                    cx.notify();
                    return true;
                }
                self.nodes.wire_cut = None;
                self.nodes.hovered_wire = None;
                self.connect_carrying_to_input(target_obj, SocketKey::INPUT, cx);
                return true;
            }
            return false;
        }
        let has_inputs = self
            .session
            .document()
            .object_sockets(target_obj)
            .iter()
            .any(|def| def.dir == SocketDir::In);
        let carry_cursor = match &self.nodes.flow {
            NodeConnectFlow::CarryingWire { cursor, .. } => Some(*cursor),
            _ => None,
        };
        match self.nodes.flow.click_target(target_obj, has_inputs) {
            NodeFlowTargetAction::NotCarrying => false,
            NodeFlowTargetAction::CancelledSameSource => {
                self.nodes.wire_cut = None;
                self.nodes.hovered_wire = None;
                cx.notify();
                true
            }
            NodeFlowTargetAction::NoInputs => {
                self.nodes.wire_cut = None;
                self.nodes.hovered_wire = None;
                self.show_toast(
                    SnackbarKind::Warning,
                    "This object has no input sockets.",
                    cx,
                );
                cx.notify();
                true
            }
            NodeFlowTargetAction::OpenedInputPicker => {
                self.nodes.picker_cursor = carry_cursor;
                self.nodes.wire_cut = None;
                self.nodes.hovered_wire = None;
                cx.notify();
                true
            }
        }
    }

    pub(crate) fn connect_carrying_to_input(
        &mut self,
        target_obj: ObjectId,
        in_key: SocketKey,
        cx: &mut Context<Self>,
    ) {
        let Some((source_obj, out_key_str, _)) = self.nodes.flow.pending_source() else {
            return;
        };
        let Some(out_key) = SocketKey::intern(out_key_str.as_ref()) else {
            return;
        };
        let compatible = self
            .session
            .document()
            .compatible_inputs(source_obj, out_key, target_obj)
            .iter()
            .any(|def| def.key == in_key);
        if !compatible {
            self.show_toast(
                SnackbarKind::Warning,
                "Incompatible socket type or cycle.",
                cx,
            );
            return;
        }
        self.connect_wire(source_obj, out_key, target_obj, in_key, cx);
    }

    pub(crate) fn start_node_header_drag(
        &mut self,
        node_id: ObjectId,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.handle_carrying_wire_click_object(node_id, cx) {
            return;
        }
        self.nodes.output_popover = None;
        self.nodes.model_info_popover = None;
        self.nodes.wire_cut = None;
        self.nodes.hovered_wire = None;
        self.nodes.flow.cancel();
        if !self.session.selection().contains(node_id) {
            self.session.select_only(node_id);
        }
        let origin = Vec2::new(pos.x.as_f32(), pos.y.as_f32());
        if self.session.invoke_translate(origin).is_done() {
            self.drag = Some(Drag::Move(MoveDrag {
                origin,
                active: true,
                duplicate: window.modifiers().alt,
                key_candidate: None,
            }));
            self.ensure_drag_poll(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn connect_wire(
        &mut self,
        from_object: ObjectId,
        from_socket: SocketKey,
        to_object: ObjectId,
        to_socket: SocketKey,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_multi = self
            .session
            .document()
            .get_socket(to_object, to_socket, SocketDir::In)
            .is_some_and(|def| def.multi);
        let result = if is_multi {
            self.session.exec(ConnectSockets {
                from_object,
                from_socket,
                to_object,
                to_socket,
            })
        } else {
            self.session.exec(RewireSocket {
                from_object,
                from_socket,
                to_object,
                to_socket,
            })
        };
        if result.is_done() {
            self.nodes.flow.cancel();
            self.nodes.hovered_wire = None;
            if self.nodes.tool_mode == NodeToolMode::GetSocket {
                self.nodes.tool_mode = NodeToolMode::Idle;
            }
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(crate) fn disconnect_socket_wires(
        &mut self,
        object_id: ObjectId,
        dir: SocketDir,
        key: SocketKey,
        cx: &mut Context<Self>,
    ) {
        let doc = self.session.document();
        let conn_ids: Vec<ConnectionId> = match dir {
            SocketDir::In => doc
                .connection_to_input(object_id, key)
                .map(|(cid, _)| vec![cid])
                .unwrap_or_default(),
            SocketDir::Out => doc
                .connections_from(object_id)
                .into_iter()
                .filter_map(|(cid, c)| (c.from_socket == key).then_some(cid))
                .collect(),
        };
        for cid in conn_ids {
            let _ = self.session.exec(DisconnectSockets { connection: cid });
            if self.nodes.hovered_wire == Some(cid) {
                self.nodes.hovered_wire = None;
            }
        }
        cx.notify();
    }

    pub(crate) fn wire_endpoints_screen(
        &self,
        conn: duckx_core::Connection,
    ) -> Option<(Point<Pixels>, Point<Pixels>)> {
        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let stack_width = (self.themes.theme.node.socket_stack.width * viewport.zoom()).max(3.0);
        let from_bounds = object_screen_bounds(doc, viewport, conn.from_object)?;
        let to_bounds = object_screen_bounds(doc, viewport, conn.to_object)?;
        let from_sockets = object_sockets_ui(doc, conn.from_object);
        let to_sockets = object_sockets_ui(doc, conn.to_object);
        let from_pt = node_wire_anchor(
            doc,
            from_bounds,
            conn.from_object,
            SocketDirectionUi::Output,
            &from_sockets,
            conn.from_socket.as_str(),
            stack_width,
        )?;
        let to_pt = node_wire_anchor(
            doc,
            to_bounds,
            conn.to_object,
            SocketDirectionUi::Input,
            &to_sockets,
            conn.to_socket.as_str(),
            stack_width,
        )?;
        Some((from_pt, to_pt))
    }

    pub(crate) fn hit_test_wire(&self, screen: Vec2) -> Option<ConnectionId> {
        if !self.themes.show_node_wires {
            return None;
        }
        let doc = self.session.document();
        let target = point(px(screen.x), px(screen.y));
        for (cid, conn) in doc.iter_connections() {
            if !endpoint_editable(doc, conn.from_object, self.session.isolated_group())
                || !endpoint_editable(doc, conn.to_object, self.session.isolated_group())
            {
                continue;
            }
            let Some((from_pt, to_pt)) = self.wire_endpoints_screen(conn) else {
                continue;
            };
            if wire_hit_test(from_pt, to_pt, target, px(WIRE_HIT_TOLERANCE_PX)) {
                return Some(cid);
            }
        }
        None
    }

    pub(crate) fn wires_intersecting_segment(&self, start: Vec2, end: Vec2) -> Vec<ConnectionId> {
        if !self.themes.show_node_wires {
            return Vec::new();
        }
        let doc = self.session.document();
        let cs = point(px(start.x), px(start.y));
        let ce = point(px(end.x), px(end.y));
        let mut hits = Vec::new();
        for (cid, conn) in doc.iter_connections() {
            if !endpoint_editable(doc, conn.from_object, self.session.isolated_group())
                || !endpoint_editable(doc, conn.to_object, self.session.isolated_group())
            {
                continue;
            }
            if let Some((from_pt, to_pt)) = self.wire_endpoints_screen(conn)
                && wire_intersects_segment(from_pt, to_pt, cs, ce)
            {
                hits.push(cid);
            }
        }
        hits
    }

    pub(crate) fn update_hovered_wire(&mut self, screen: Vec2, cx: &mut Context<Self>) {
        let doc = self.session.document();
        let blocked = !self.themes.show_node_wires
            || !self.nodes.flow.is_idle()
            || self.nodes.wire_cut.is_some()
            || self.drag.is_some()
            || self.menu.is_some()
            || self.nodes.param_context_menu.is_some()
            || self.nodes.output_popover.is_some()
            || self.nodes.color_ramp_tools_popover.is_some()
            || self.nodes.model_info_popover.is_some()
            || self.ai_nodes.attach_popover.is_some()
            || self.ai_nodes.is_picking()
            || self.nodes.place_picker.is_some()
            || self.nodes.wire_move_picker.is_some()
            || self.chrome.settings_open
            || self.chrome.new_doc_modal_open
            || self.chrome.open_doc_modal_open
            || self.custom_svg.is_modal_open()
            || doc.connection_count() == 0
            || screen.x < 0.0
            || screen.y < 0.0;
        if blocked {
            let changed = self.nodes.hovered_wire.take().is_some()
                | self.nodes.hovered_wire_cursor.take().is_some();
            if changed {
                cx.notify();
            }
            return;
        }
        let viewport = self.session.context().viewport();
        let isolated = self.session.isolated_group();
        let pt = point(px(screen.x), px(screen.y));
        let over_object = doc
            .iter_objects()
            .filter(|(id, _)| endpoint_visible(doc, *id, isolated))
            .filter_map(|(id, _)| object_screen_bounds(doc, viewport, id))
            .any(|b| b.contains(&pt));
        let next = if over_object {
            None
        } else {
            self.hit_test_wire(screen).filter(|cid| {
                let Some(conn) = doc.connection(*cid) else {
                    return false;
                };
                let stack_width =
                    (self.themes.theme.node.socket_stack.width * viewport.zoom()).max(3.0);
                let over_socket_stack = |obj_id: ObjectId, side: SocketDirectionUi| {
                    let count = object_sockets_ui(doc, obj_id)
                        .into_iter()
                        .filter(|s| s.dir == side && s.connected)
                        .count();
                    let Some(bounds) = object_screen_bounds(doc, viewport, obj_id) else {
                        return false;
                    };
                    gpui_duckx::socket_stack_bounds_with_width(bounds, side, count, stack_width)
                        .is_some_and(|sb| sb.contains(&pt))
                };
                !over_socket_stack(conn.from_object, SocketDirectionUi::Output)
                    && !over_socket_stack(conn.to_object, SocketDirectionUi::Input)
            })
        };
        let next_cursor = next.map(|_| pt);
        if next != self.nodes.hovered_wire
            || (next.is_some() && next_cursor != self.nodes.hovered_wire_cursor)
        {
            self.nodes.hovered_wire = next;
            self.nodes.hovered_wire_cursor = next_cursor;
            cx.notify();
        }
    }

    pub(crate) fn cut_wire(&mut self, cid: ConnectionId, cx: &mut Context<Self>) -> bool {
        if self
            .session
            .exec(DisconnectSockets { connection: cid })
            .is_done()
        {
            self.nodes.hovered_wire = None;
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(crate) fn active_wire_slash_mode(&self) -> Option<WireSlashMode> {
        match &self.drag {
            Some(Drag::WireCut { mode, .. }) if self.nodes.wire_cut.is_some() => Some(*mode),
            _ => None,
        }
    }

    pub(crate) fn compute_reroute_slash_bundles(
        &self,
        start: Vec2,
        end: Vec2,
    ) -> Vec<RerouteSlashPreview> {
        if !self.themes.show_node_wires {
            return Vec::new();
        }
        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let cs = point(px(start.x), px(start.y));
        let ce = point(px(end.x), px(end.y));
        let mut groups: HashMap<(ObjectId, SocketKey), (Vec<ConnectionId>, Vec<Vec2>)> =
            HashMap::new();
        for (cid, conn) in doc.iter_connections() {
            if !endpoint_editable(doc, conn.from_object, self.session.isolated_group())
                || !endpoint_editable(doc, conn.to_object, self.session.isolated_group())
            {
                continue;
            }
            if let Some((from_pt, to_pt)) = self.wire_endpoints_screen(conn)
                && let Some(hit_pt) =
                    gpui_duckx::wire_segment_intersection(from_pt, to_pt, cs, ce)
            {
                let world_hit = viewport
                    .screen_to_world(Vec2::new(hit_pt.x.as_f32(), hit_pt.y.as_f32()));
                let entry = groups
                    .entry((conn.from_object, conn.from_socket))
                    .or_default();
                entry.0.push(cid);
                entry.1.push(world_hit);
            }
        }
        if groups.is_empty() {
            return Vec::new();
        }
        let start_w = viewport.screen_to_world(start);
        let end_w = viewport.screen_to_world(end);
        let dx = end_w.x - start_w.x;
        let dy = end_w.y - start_w.y;
        let len = dx.hypot(dy);
        let (ux, uy) = if len >= 1e-3 {
            (dx / len, dy / len)
        } else {
            (0.0, 1.0)
        };
        let mut items: Vec<(f32, ObjectId, SocketKey, Vec<ConnectionId>)> = groups
            .into_iter()
            .map(|((from_object, from_socket), (mut conns, hits))| {
                conns.sort_by_key(|c| (c.index(), c.generation()));
                let n = hits.len().max(1) as f32;
                let mx: f32 = hits.iter().map(|p| p.x).sum::<f32>() / n;
                let my: f32 = hits.iter().map(|p| p.y).sum::<f32>() / n;
                let proj = (mx - start_w.x) * ux + (my - start_w.y) * uy;
                (proj, from_object, from_socket, conns)
            })
            .collect();
        items.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.index().cmp(&b.1.index()))
                .then_with(|| a.2.as_str().cmp(b.2.as_str()))
        });
        let mut projections: Vec<f32> = items.iter().map(|i| i.0).collect();
        relax_bundle_positions(&mut projections, MIN_REROUTE_BUNDLE_SPACING);
        items
            .into_iter()
            .zip(projections)
            .map(|((_, from_object, from_socket, connections), s)| {
                let world_center = Vec2::new(start_w.x + ux * s, start_w.y + uy * s);
                let screen_vec = viewport.world_to_screen(world_center);
                let ty = doc
                    .get_socket(from_object, from_socket, SocketDir::Out)
                    .map(|d| d.ty)
                    .unwrap_or(SocketType::Any);
                RerouteSlashPreview {
                    connections,
                    world_center,
                    screen_center: point(px(screen_vec.x), px(screen_vec.y)),
                    ty,
                }
            })
            .collect()
    }

    pub(crate) fn finish_wire_cut(
        &mut self,
        end: Vec2,
        mode: WireSlashMode,
        button: gpui_duckx::PointerButton,
        start_pointer: Option<CanvasPointer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut cut) = self.nodes.wire_cut.take() else {
            return;
        };
        cut.update(point(px(end.x), px(end.y)));
        let start = Vec2::new(cut.start.x.as_f32(), cut.start.y.as_f32());
        match mode {
            WireSlashMode::Cut => {
                if cut.is_slash() {
                    let to_remove = self.wires_intersecting_segment(start, end);
                    for cid in to_remove {
                        let _ = self.session.exec(DisconnectSockets { connection: cid });
                    }
                    self.nodes.hovered_wire = None;
                    cx.notify();
                } else if let Some(cid) = self.hit_test_wire(start) {
                    self.cut_wire(cid, cx);
                } else if let Some(ptr) = start_pointer {
                    self.open_menu(ptr, window, cx);
                } else {
                    self.session.clear_selection();
                    cx.notify();
                }
            }
            WireSlashMode::Reroute => {
                if cut.is_slash() {
                    let previews = self.compute_reroute_slash_bundles(start, end);
                    if !previews.is_empty() {
                        let parent = self.isolated_node_group();
                        let bundles = previews
                            .into_iter()
                            .map(|p| duckx_core::RerouteBundleSpec {
                                connections: p.connections,
                                position: p.world_center,
                                parent,
                            })
                            .collect();
                        let _ = self
                            .session
                            .exec(duckx_core::SpliceReroutesOnWires { bundles });
                        if button == gpui_duckx::PointerButton::Primary {
                            self.nodes.tool_mode = NodeToolMode::Idle;
                        }
                    }
                    self.nodes.hovered_wire = None;
                    cx.notify();
                } else if let Some(cid) = self.hit_test_wire(start) {
                    let world = self.session.context().viewport().screen_to_world(start);
                    if self
                        .place_node_on_wire(NodeKind::Reroute, world, cid, cx)
                        .is_none()
                        && button == gpui_duckx::PointerButton::Primary
                    {
                        self.place_node_at(NodeKind::Reroute, world, window, cx);
                    }
                } else if button == gpui_duckx::PointerButton::Primary {
                    let world = self.session.context().viewport().screen_to_world(start);
                    self.place_node_at(NodeKind::Reroute, world, window, cx);
                } else if let Some(ptr) = start_pointer {
                    self.open_menu(ptr, window, cx);
                } else {
                    self.session.clear_selection();
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn prompt_image_input_file(
        &mut self,
        node_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rx) = cx.update(|_, cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Choose image".into()),
                })
            }) else {
                return;
            };
            let path = match picker_outcome(rx.await).map_picked(|paths| paths.into_iter().next()) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                let Some(Payload::Node(node)) = this.session.document().object_payload(node_id)
                else {
                    return;
                };
                if !matches!(node.params, NodeParams::ImageInput { .. }) {
                    return;
                }
                this.set_node_params(
                    node_id,
                    NodeParams::ImageInput {
                        source: path.to_string_lossy().into_owned(),
                    },
                    false,
                    cx,
                );
            });
        })
        .detach();
    }

    pub(crate) fn prompt_lut_3d_file(
        &mut self,
        node_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rx) = cx.update(|_, cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Choose 3D LUT (.cube)".into()),
                })
            }) else {
                return;
            };
            let path = match picker_outcome(rx.await).map_picked(|paths| paths.into_iter().next()) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                let Some(Payload::Node(node)) = this.session.document().object_payload(node_id)
                else {
                    return;
                };
                let NodeParams::Lut3d(mut p) = node.params else {
                    return;
                };
                p.path = path.to_string_lossy().into_owned();
                this.set_node_params(node_id, NodeParams::Lut3d(p), false, cx);
            });
        })
        .detach();
    }

    pub(crate) fn set_output_format(
        &mut self,
        sink_id: ObjectId,
        format: OutputImageFormat,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::Node(mut node)) = self.session.document().object_payload(sink_id) else {
            return;
        };
        let NodeParams::ImageOutput(ref mut settings) = node.params else {
            return;
        };
        apply_output_format_to_settings(settings, format);
        if self
            .session
            .exec(SetNode {
                id: sink_id,
                node,
                coalesce: false,
            })
            .is_done()
        {
            cx.notify();
        }
    }

    pub(crate) fn prompt_output_save_path(
        &mut self,
        sink_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt_output_save_path_inner(sink_id, false, window, cx);
    }

    fn prompt_output_save_path_inner(
        &mut self,
        sink_id: ObjectId,
        save_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (sink_format, existing_path) = match self.session.document().object_payload(sink_id) {
            Some(Payload::Node(node)) => match &node.params {
                NodeParams::ImageOutput(settings) => {
                    (settings.format, settings.auto_save_path.clone())
                }
                _ => (OutputImageFormat::Png, None),
            },
            _ => (OutputImageFormat::Png, None),
        };
        let start_dir = existing_path
            .as_deref()
            .map(|stored| resolve_auto_save_path(stored, self.doc_io.path.as_deref()))
            .filter(|(_, ok)| *ok)
            .and_then(|(resolved, _)| resolved.parent().map(Path::to_path_buf))
            .or_else(|| {
                self.doc_io
                    .path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
            })
            .unwrap_or_else(|| PathBuf::from("."));
        let default_ext = sink_format.extension();
        let wired_name = self.session.document().output_file_name(sink_id);
        let suggested = {
            let existing_stem = existing_path
                .as_deref()
                .and_then(|p| Path::new(p).file_stem())
                .and_then(|s| s.to_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let base = wired_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .or(existing_stem)
                .or_else(|| {
                    self.session
                        .document()
                        .object(sink_id)
                        .map(|o| o.name().trim())
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or("output");
            format!("{base}.{default_ext}")
        };
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rx) = cx.update(|_, cx| cx.prompt_for_new_path(&start_dir, Some(&suggested)))
            else {
                return;
            };
            let mut chosen = match picker_outcome(rx.await) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            if chosen.extension().is_none() {
                chosen.set_extension(default_ext);
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(Payload::Node(mut node)) =
                    this.session.document().object_payload(sink_id)
                else {
                    return;
                };
                let NodeParams::ImageOutput(ref mut settings) = node.params else {
                    return;
                };
                if let Some(picked_fmt) = OutputImageFormat::from_path(&chosen) {
                    settings.format = picked_fmt;
                }
                let normalized = normalize_auto_save_path(&chosen, this.doc_io.path.as_deref());
                let (_, parent_ok) =
                    resolve_auto_save_path(&normalized, this.doc_io.path.as_deref());
                if !parent_ok {
                    this.nodes.sinks.entry(sink_id).or_default().auto_save_error = Some(
                        "Selected folder does not exist (directories are not created automatically)."
                            .to_string(),
                    );
                } else {
                    this.nodes.sinks.entry(sink_id).or_default().auto_save_error = None;
                }
                if let Some(stem) = chosen
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(OutputSettings::sanitize_file_stem)
                {
                    settings.file_name = stem;
                }
                settings.auto_save_path = Some(normalized);
                let _ = this.session.exec(SetNode {
                    id: sink_id,
                    node,
                    coalesce: false,
                });
                if save_after && parent_ok {
                    this.trigger_sink_full_save(sink_id, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn apply_output_format_to_settings(settings: &mut OutputSettings, format: OutputImageFormat) {
    settings.format = format;
    if let Some(existing) = settings.auto_save_path.as_deref() {
        settings.auto_save_path = Some(format.apply_to_path_str(existing));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::math::Vec2;
    use duckx_core::{Group, PreviewResolution, Session, SetText, Text};

    #[test]
    fn normalize_and_resolve_save_path_prefers_doc_relative_and_never_creates_dirs() {
        let temp = std::env::temp_dir().join("duckx_node_path_norm_test");
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(temp.join("exports")).unwrap();
        let doc_file = temp.join("project.duckx");

        let inside = temp.join("exports").join("out.png");
        let rel = normalize_auto_save_path(&inside, Some(&doc_file));
        assert_eq!(rel, "exports/out.png");

        let (resolved_ok, exists_ok) = resolve_auto_save_path(&rel, Some(&doc_file));
        assert_eq!(resolved_ok, inside);
        assert!(exists_ok);

        let missing_rel = "does_not_exist/nested/out.png";
        let (resolved_missing, exists_missing) =
            resolve_auto_save_path(missing_rel, Some(&doc_file));
        assert!(!exists_missing);
        assert!(!resolved_missing.parent().unwrap().exists());

        let outside = std::env::temp_dir().join("other_dir_for_duckx_test.png");
        let abs = normalize_auto_save_path(&outside, Some(&doc_file));
        assert_eq!(PathBuf::from(&abs), outside);

        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn upstream_eval_signature_ignores_auto_flags_and_transform_but_tracks_params_and_wires() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(val_id) = session.exec(AddObject {
            name: "Val".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Value)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        let OpResult::Done(inv_id) = session.exec(AddObject {
            name: "Invert".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Invert)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };
        let OpResult::Done(sink_id) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!();
        };

        assert!(
            session
                .exec(ConnectSockets {
                    from_object: inv_id,
                    from_socket: SocketKey::IMAGE,
                    to_object: sink_id,
                    to_socket: SocketKey::IMAGE,
                })
                .is_done()
        );
        let sig0 = upstream_eval_signature(session.document(), sink_id);

        // Changing auto_enabled / auto_delay_ms / auto_save_path must NOT invalidate signature.
        let Payload::Node(mut sink_node) = session.document().object_payload(sink_id).unwrap()
        else {
            panic!();
        };
        sink_node.params = NodeParams::ImageOutput(OutputSettings {
            auto_enabled: false,
            auto_delay_ms: 900,
            preview: PreviewResolution::Percent(50),
            format: OutputImageFormat::Tiff,
            auto_save_enabled: false,
            auto_save_path: Some("out.tif".into()),
            file_name: String::new(),
        });
        assert!(
            session
                .exec(SetNode {
                    id: sink_id,
                    node: sink_node.clone(),
                    coalesce: false,
                })
                .is_done()
        );
        assert_eq!(upstream_eval_signature(session.document(), sink_id), sig0);

        // Changing output format swaps the saved file extension without invalidating preview signature.
        let Payload::Node(mut fmt_node) = session.document().object_payload(sink_id).unwrap()
        else {
            panic!();
        };
        let NodeParams::ImageOutput(ref mut fmt_settings) = fmt_node.params else {
            panic!();
        };
        apply_output_format_to_settings(fmt_settings, OutputImageFormat::Jpeg);
        assert_eq!(fmt_settings.format, OutputImageFormat::Jpeg);
        assert_eq!(fmt_settings.auto_save_path.as_deref(), Some("out.jpg"));
        apply_output_format_to_settings(fmt_settings, OutputImageFormat::Tiff);
        assert_eq!(fmt_settings.format, OutputImageFormat::Tiff);
        assert_eq!(fmt_settings.auto_save_path.as_deref(), Some("out.tif"));

        // Changing preview resolution DOES change signature.
        if let NodeParams::ImageOutput(ref mut s) = sink_node.params {
            s.preview = PreviewResolution::LongEdge(128);
        }
        assert!(
            session
                .exec(SetNode {
                    id: sink_id,
                    node: sink_node,
                    coalesce: false,
                })
                .is_done()
        );
        let sig1 = upstream_eval_signature(session.document(), sink_id);
        assert_ne!(sig1, sig0);

        // Connecting Val -> Invert.amount changes signature and changing Val changes signature.
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: val_id,
                    from_socket: SocketKey::VALUE,
                    to_object: inv_id,
                    to_socket: SocketKey::AMOUNT,
                })
                .is_done()
        );
        let sig2 = upstream_eval_signature(session.document(), sink_id);
        assert_ne!(sig2, sig1);
    }

    #[test]
    fn rasterize_signature_tracks_text_edits_and_group_children() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "Label".into(),
            object: NewObject::Text(Text::new("4K")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text");
        };
        let OpResult::Done(raster_id) = session.exec(AddObject {
            name: "Raster".into(),
            object: NewObject::Node(NodePayload::from_params(
                NodeParams::Rasterize { scale: 2.0 },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rasterize");
        };
        let OpResult::Done(sink_id) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add output");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: text_id,
                    from_socket: SocketKey::OBJECT,
                    to_object: raster_id,
                    to_socket: SocketKey::OBJECT,
                })
                .is_done()
        );
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: raster_id,
                    from_socket: SocketKey::IMAGE,
                    to_object: sink_id,
                    to_socket: SocketKey::IMAGE,
                })
                .is_done()
        );
        let sig_text = upstream_eval_signature(session.document(), sink_id);
        assert!(
            session
                .exec(SetText {
                    id: text_id,
                    text: Text::new("8K"),
                    coalesce: false,
                })
                .is_done()
        );
        assert_ne!(
            upstream_eval_signature(session.document(), sink_id),
            sig_text
        );
        let (text_wire, _) = session
            .document()
            .connection_to_input(raster_id, SocketKey::OBJECT)
            .expect("text wire");
        assert!(
            session
                .exec(DisconnectSockets {
                    connection: text_wire,
                })
                .is_done()
        );

        let OpResult::Done(group_id) = session.exec(AddObject {
            name: "Group".into(),
            object: NewObject::Group(Group::new(200.0, 80.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add group");
        };
        let OpResult::Done(child_id) = session.exec(AddObject {
            name: "Child".into(),
            object: NewObject::Text(Text::new("child")),
            transform: Transform2D::IDENTITY,
            parent: Some(group_id),
        }) else {
            panic!("add child");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: group_id,
                    from_socket: SocketKey::OBJECT,
                    to_object: raster_id,
                    to_socket: SocketKey::OBJECT,
                })
                .is_done()
        );
        let sig_group = upstream_eval_signature(session.document(), sink_id);
        assert!(
            session
                .exec(SetText {
                    id: child_id,
                    text: Text::new("edited"),
                    coalesce: false,
                })
                .is_done()
        );
        assert_ne!(
            upstream_eval_signature(session.document(), sink_id),
            sig_group
        );
    }

    #[test]
    fn rasterize_signature_tracks_outline_text() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "Label".into(),
            object: NewObject::Text(Text::new("4K")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text");
        };
        let OpResult::Done(outline_id) = session.exec(AddObject {
            name: "Outline".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::CreateOutline)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add outline");
        };
        let OpResult::Done(raster_id) = session.exec(AddObject {
            name: "Raster".into(),
            object: NewObject::Node(NodePayload::from_params(
                NodeParams::Rasterize { scale: 2.0 },
                false,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rasterize");
        };
        let OpResult::Done(sink_id) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add output");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: text_id,
                    from_socket: SocketKey::TEXT,
                    to_object: outline_id,
                    to_socket: SocketKey::TEXT,
                })
                .is_done()
        );
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: outline_id,
                    from_socket: SocketKey::PATH,
                    to_object: raster_id,
                    to_socket: SocketKey::PATH,
                })
                .is_done()
        );
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: raster_id,
                    from_socket: SocketKey::IMAGE,
                    to_object: sink_id,
                    to_socket: SocketKey::IMAGE,
                })
                .is_done()
        );
        let sig = upstream_eval_signature(session.document(), sink_id);
        assert!(
            session
                .exec(SetText {
                    id: text_id,
                    text: Text::new("8K"),
                    coalesce: false,
                })
                .is_done()
        );
        assert_ne!(upstream_eval_signature(session.document(), sink_id), sig);
    }

    #[test]
    fn classify_sink_change_distinguishes_initial_hydration_from_edits() {
        assert_eq!(
            classify_sink_change(true, true, true, true),
            SinkChangeAction::IdleOnOpen
        );
        assert_eq!(
            classify_sink_change(true, false, true, true),
            SinkChangeAction::ScheduleHydration
        );
        assert_eq!(
            classify_sink_change(false, true, true, true),
            SinkChangeAction::ScheduleEditDebounce
        );
        assert_eq!(
            classify_sink_change(false, false, true, true),
            SinkChangeAction::ScheduleEditDebounce
        );
        assert_eq!(
            classify_sink_change(true, false, true, false),
            SinkChangeAction::StayManual
        );
        assert_eq!(
            classify_sink_change(false, false, true, false),
            SinkChangeAction::StayManual
        );
        assert_eq!(
            classify_sink_change(true, true, false, true),
            SinkChangeAction::ClearEmpty
        );
        assert_eq!(
            classify_sink_change(false, false, false, false),
            SinkChangeAction::ClearEmpty
        );
    }

    #[test]
    fn select_next_hydration_sink_prefers_closest_visible_and_skips_offscreen() {
        let mut session = Session::new(Vec2::new(1000.0, 800.0));
        let add_sink = |session: &mut Session, name: &str, x: f32, y: f32| {
            let OpResult::Done(id) = session.exec(AddObject {
                name: name.into(),
                object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
                transform: Transform2D {
                    translation: Vec2::new(x, y),
                    ..Transform2D::IDENTITY
                },
                parent: None,
            }) else {
                panic!("add sink {name}");
            };
            id
        };

        // Viewport world bounds default to roughly 0..1000 x 0..800 (center ~ 500, 400).
        let vp_bounds = session.context().viewport().world_bounds();
        let center = Vec2::new(
            (vp_bounds.min.x + vp_bounds.max.x) * 0.5,
            (vp_bounds.min.y + vp_bounds.max.y) * 0.5,
        );

        let offscreen = add_sink(
            &mut session,
            "Offscreen",
            center.x + 5000.0,
            center.y + 5000.0,
        );
        let far_visible = add_sink(&mut session, "Far", center.x + 380.0, center.y);
        let near_visible = add_sink(&mut session, "Near", center.x - 100.0, center.y - 100.0);
        let offscreen_with_visible_target = add_sink(
            &mut session,
            "OffscreenWithTarget",
            center.x - 6000.0,
            center.y - 6000.0,
        );
        let OpResult::Done(visible_img) = session.exec(AddObject {
            name: "TargetImg".into(),
            object: NewObject::Image {
                width: 100.0,
                height: 100.0,
                bytes: vec![1, 2, 3],
            },
            transform: Transform2D {
                translation: Vec2::new(center.x + 200.0, center.y),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add target image");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: offscreen_with_visible_target,
                    from_socket: SocketKey::IMAGE,
                    to_object: visible_img,
                    to_socket: SocketKey::IMAGE,
                })
                .is_done()
        );

        let live_sinks = vec![
            (offscreen, LiveSinkKind::Image(OutputSettings::default())),
            (far_visible, LiveSinkKind::Image(OutputSettings::default())),
            (near_visible, LiveSinkKind::Image(OutputSettings::default())),
            (
                offscreen_with_visible_target,
                LiveSinkKind::Image(OutputSettings::default()),
            ),
        ];
        let mut sinks = HashMap::new();
        for (id, _) in &live_sinks {
            sinks.insert(
                *id,
                SinkRuntimeState {
                    needs_hydration: true,
                    ..Default::default()
                },
            );
        }

        // Closest visible sink is chosen first.
        let picked1 = select_next_hydration_sink(
            session.document(),
            &live_sinks,
            &sinks,
            &[],
            None,
            vp_bounds,
        );
        assert_eq!(picked1, Some(near_visible));

        // Pinned offscreen sink takes priority (distance 0.0).
        let pins = vec![PinnedNode {
            id: offscreen,
            origin: point(px(0.0), px(0.0)),
        }];
        let picked_pinned = select_next_hydration_sink(
            session.document(),
            &live_sinks,
            &sinks,
            &pins,
            None,
            vp_bounds,
        );
        assert_eq!(picked_pinned, Some(offscreen));

        // Mark near_visible as active/done and offscreen unpinned; next should be offscreen_with_visible_target (dist ~80+50 vs far ~300).
        sinks.get_mut(&near_visible).unwrap().needs_hydration = false;
        let picked2 = select_next_hydration_sink(
            session.document(),
            &live_sinks,
            &sinks,
            &[],
            None,
            vp_bounds,
        );
        assert_eq!(picked2, Some(offscreen_with_visible_target));

        // Mark remaining visible sinks hydrated; unpinned offscreen sink is skipped.
        sinks
            .get_mut(&offscreen_with_visible_target)
            .unwrap()
            .needs_hydration = false;
        sinks.get_mut(&far_visible).unwrap().needs_hydration = false;
        let picked3 = select_next_hydration_sink(
            session.document(),
            &live_sinks,
            &sinks,
            &[],
            None,
            vp_bounds,
        );
        assert_eq!(picked3, None);
    }

    #[test]
    fn reroute_slash_spacing_separates_close_groups_and_preserves_center() {
        let mut s = vec![100.0, 110.0, 120.0];
        relax_bundle_positions(&mut s, MIN_REROUTE_BUNDLE_SPACING);
        assert!((s[0] - 74.0).abs() < 1e-4, "s[0]={}", s[0]);
        assert!((s[1] - 110.0).abs() < 1e-4, "s[1]={}", s[1]);
        assert!((s[2] - 146.0).abs() < 1e-4, "s[2]={}", s[2]);
    }
}
