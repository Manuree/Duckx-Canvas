//! Loopback Live AI Bridge protocol, instance discovery, and zero-token derived cursor extraction.
//!
//! No GPUI or windowing dependency. Desktop windows publish a discovery manifest under
//! [`AppPaths::live_dir`] pointing at a loopback TCP NDJSON endpoint (`127.0.0.1:<port>`)
//! authenticated with a per-instance random token.
//!
//! AI clients send ordinary [`Command`] batches (with an optional short batch `label`);
//! [`extract_derived_cursor_steps`] computes target world positions and action labels directly
//! from commands and post-exec [`CommandResult`]s so cursor motion costs zero extra tokens.

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::command::{Command, CommandResult};
use crate::data::Document;
use crate::math::{Aabb, Vec2};
use crate::paths::AppPaths;

/// Current NDJSON wire protocol version for the Live AI Bridge.
pub const LIVE_PROTOCOL_VERSION: u32 = 1;

/// Maximum NDJSON line size accepted by the bridge listener / client (16 MiB).
pub const LIVE_MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Probe timeout when checking whether a discovered manifest's TCP port is still alive.
const PROBE_TIMEOUT: Duration = Duration::from_millis(120);

static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

fn default_true() -> bool {
    true
}

/// Published metadata for a running Duckx Canvas desktop window with an active Live Bridge.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveInstanceInfo {
    pub version: u32,
    pub instance_id: String,
    pub pid: u32,
    /// Loopback TCP socket address, always `127.0.0.1:<port>`.
    pub addr: String,
    pub token: String,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub started_at_ms: u64,
}

impl LiveInstanceInfo {
    pub fn matches_target(&self, target: &str) -> bool {
        let t = target.trim();
        if t.is_empty() || t.eq_ignore_ascii_case("auto") {
            return true;
        }
        if self.instance_id == t || self.addr == t || self.pid.to_string() == t {
            return true;
        }
        if !self.title.is_empty() {
            let t_stem = t
                .strip_suffix(".duckx")
                .or_else(|| t.strip_suffix(".DUCKX"))
                .unwrap_or(t);
            if name_eq(&self.title, t) || name_eq(&self.title, t_stem) {
                return true;
            }
        }
        if let Some(fp) = &self.file_path {
            if paths_match(Path::new(fp), Path::new(t)) {
                return true;
            }
            if let Some(name) = Path::new(fp).file_name().and_then(|n| n.to_str())
                && name_eq(name, t)
            {
                return true;
            }
            if let Some(stem) = Path::new(fp).file_stem().and_then(|n| n.to_str())
                && name_eq(stem, t)
            {
                return true;
            }
        }
        false
    }
}

fn name_eq(a: &str, b: &str) -> bool {
    if cfg!(target_os = "windows") {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn normalize_path_for_compare(p: &Path) -> PathBuf {
    let raw = p.to_string_lossy();
    let stripped = if let Some(rest) = raw.strip_prefix(r"\\?\") {
        let mut chars = rest.chars();
        if matches!(
            (chars.next(), chars.next()),
            (Some(drive), Some(':')) if drive.is_ascii_alphabetic()
        ) {
            PathBuf::from(rest)
        } else {
            p.to_path_buf()
        }
    } else {
        p.to_path_buf()
    };
    if stripped.exists()
        && let Ok(canon) = fs::canonicalize(&stripped)
    {
        let s = canon.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
        return canon;
    }
    stripped
}

fn paths_match(a: &Path, b: &Path) -> bool {
    let na = normalize_path_for_compare(a);
    let nb = normalize_path_for_compare(b);
    if cfg!(target_os = "windows") {
        na.to_string_lossy()
            .eq_ignore_ascii_case(&nb.to_string_lossy())
    } else {
        na == nb
    }
}

/// Generates a 32-hex-character random session token without extra dependencies.
pub fn generate_live_token() -> String {
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id() as u64;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h1 = RandomState::new().build_hasher();
    h1.write_u64(pid);
    h1.write_u64(seq);
    h1.write_u128(nanos);
    let mut h2 = RandomState::new().build_hasher();
    h2.write_u128(nanos.rotate_left(17));
    h2.write_u64(seq.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    h2.write_u64(pid.rotate_left(11));
    format!("{:016x}{:016x}", h1.finish(), h2.finish())
}

/// Current epoch timestamp in milliseconds.
pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

/// Atomically writes a [`LiveInstanceInfo`] manifest into [`AppPaths::live_dir`].
pub fn write_instance_manifest(info: &LiveInstanceInfo) -> io::Result<PathBuf> {
    write_instance_manifest_in_dir(&AppPaths::resolve().live_dir(), info)
}

/// Atomically writes a [`LiveInstanceInfo`] manifest into `dir`.
pub fn write_instance_manifest_in_dir(dir: &Path, info: &LiveInstanceInfo) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let final_path = dir.join(format!("{}.json", sanitize_filename(&info.instance_id)));
    let tmp_path = dir.join(format!(
        ".{}.{}.tmp",
        sanitize_filename(&info.instance_id),
        TOKEN_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let bytes = serde_json::to_vec_pretty(info)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(&tmp_path, bytes)?;
    if let Err(err) = fs::rename(&tmp_path, &final_path) {
        // On Windows rename may fail if destination already exists.
        if final_path.exists() {
            let _ = fs::remove_file(&final_path);
            fs::rename(&tmp_path, &final_path)?;
        } else {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    }
    Ok(final_path)
}

fn sanitize_filename(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Removes a previously written manifest file, ignoring missing-file errors.
pub fn remove_instance_manifest(path: &Path) {
    let _ = fs::remove_file(path);
}

fn probe_addr(addr: &str) -> bool {
    let Ok(sock) = addr.parse::<SocketAddr>() else {
        return false;
    };
    if !sock.ip().is_loopback() {
        return false;
    }
    TcpStream::connect_timeout(&sock, PROBE_TIMEOUT).is_ok()
}

/// Lists all reachable live desktop instances under [`AppPaths::live_dir`],
/// pruning stale manifests whose TCP listener is no longer reachable.
pub fn list_live_instances() -> Vec<LiveInstanceInfo> {
    list_live_instances_in_dir(&AppPaths::resolve().live_dir())
}

/// Lists all reachable live desktop instances under `dir`, pruning stale manifests.
pub fn list_live_instances_in_dir(dir: &Path) -> Vec<LiveInstanceInfo> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut live = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(info) = serde_json::from_str::<LiveInstanceInfo>(&raw) else {
            let _ = fs::remove_file(&path);
            continue;
        };
        if info.version != LIVE_PROTOCOL_VERSION || !probe_addr(&info.addr) {
            let _ = fs::remove_file(&path);
            continue;
        }
        live.push(info);
    }
    live.sort_by(|a, b| {
        b.started_at_ms
            .cmp(&a.started_at_ms)
            .then_with(|| a.instance_id.cmp(&b.instance_id))
    });
    live
}

/// Resolves a target running desktop instance from [`AppPaths::live_dir`].
pub fn resolve_live_instance(target: Option<&str>) -> Result<LiveInstanceInfo, String> {
    resolve_live_instance_in_dir(&AppPaths::resolve().live_dir(), target)
}

/// Resolves a target running desktop instance from `dir`.
pub fn resolve_live_instance_in_dir(
    dir: &Path,
    target: Option<&str>,
) -> Result<LiveInstanceInfo, String> {
    let instances = list_live_instances_in_dir(dir);
    if instances.is_empty() {
        return Err(
            "No running Duckx Canvas desktop window found. Open the app first or run without `--live`/`--attach`."
                .to_string(),
        );
    }

    let trimmed = target.map(str::trim).filter(|s| !s.is_empty());
    match trimmed {
        None | Some("auto") => Ok(instances[0].clone()),
        Some(t) => {
            let matches: Vec<LiveInstanceInfo> = instances
                .into_iter()
                .filter(|info| info.matches_target(t))
                .collect();
            match matches.len() {
                0 => Err(format!(
                    "No running Duckx Canvas window matches target `{t}`"
                )),
                1 => Ok(matches[0].clone()),
                _ => Ok(matches[0].clone()),
            }
        }
    }
}

/// Authenticated NDJSON request envelope sent from CLI/MCP clients to the desktop app.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiveWireRequest {
    pub token: String,
    pub request: LiveRequest,
}

/// Logical operation requested over the Live AI Bridge.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LiveRequest {
    Ping,
    Context,
    Exec {
        commands: Vec<Command>,
        #[serde(default = "default_true")]
        atomic: bool,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        agent_name: Option<String>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        instant: bool,
        #[serde(default)]
        strict: bool,
    },
    Inspect {
        #[serde(default)]
        mode: String,
        #[serde(default)]
        ref_selector: Option<String>,
        #[serde(default)]
        tree: bool,
        #[serde(default)]
        keys: Vec<String>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        in_rect: Option<[f32; 4]>,
        #[serde(default)]
        in_viewport: bool,
        #[serde(default)]
        full: bool,
        #[serde(default)]
        sockets: bool,
        #[serde(default)]
        text: bool,
        #[serde(default)]
        width: Option<usize>,
        #[serde(default)]
        height: Option<usize>,
    },
    Tx {
        action: String,
        #[serde(default)]
        tag: Option<String>,
    },
    Presence {
        #[serde(default)]
        agent_name: Option<String>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        status: Option<String>,
        #[serde(default = "default_true")]
        active: bool,
    },
    Flush,
    Save {
        #[serde(default)]
        path: Option<String>,
    },
    Export {
        #[serde(default)]
        ref_selector: Option<String>,
        #[serde(default, rename = "container", alias = "frame")]
        frame: Option<String>,
        #[serde(default)]
        keys: Vec<String>,
        /// `"png"` (default), `"jpeg"`/`"jpg"`, `"webp"`, `"bmp"`, `"tga"`, `"qoi"`, `"tiff"`/`"tif"`, or `"svg"`.
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        scale: Option<f32>,
        #[serde(default)]
        padding: f32,
        #[serde(default)]
        background: Option<[f32; 4]>,
    },
    RenderNode {
        #[serde(default)]
        sink: Option<String>,
        /// Target image format (`png`, `jpeg`, `tiff`, `exr`, `webp`, `bmp`, `tga`, `qoi`, `hdr`, `pnm`); defaults to sink's format.
        #[serde(default)]
        format: Option<String>,
        /// Optional longest-edge preview cap in pixels (e.g. `1024`) for faster iterative inspection.
        #[serde(default)]
        max_edge: Option<u32>,
        /// When `true` and `format` is not web-previewable (e.g. EXR/TIFF/HDR), also return `preview_png_base64`.
        #[serde(default)]
        include_preview: bool,
    },
}

/// NDJSON response envelope returned by the desktop app.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LiveResponse {
    Ok { data: Value },
    Err { code: String, message: String },
}

impl LiveResponse {
    pub fn ok(data: Value) -> Self {
        Self::Ok { data }
    }

    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Err {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Viewport state snapshot exposed to attached AI agents.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveViewportSnapshot {
    pub center: [f32; 2],
    pub zoom: f32,
    pub screen_size: [f32; 2],
    pub world_bounds: [f32; 4],
}

/// Summary of an object currently selected by the user in the desktop app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveSelectionItem {
    pub key: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub bounds: Option<[f32; 4]>,
}

/// Full live editor context returned by [`LiveRequest::Context`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveContextSnapshot {
    pub instance_id: String,
    pub pid: u32,
    #[serde(default)]
    pub file_path: Option<String>,
    pub title: String,
    pub epoch: u64,
    pub dirty: bool,
    #[serde(default)]
    pub object_count: usize,
    #[serde(default)]
    pub visible_object_count: usize,
    pub tool: String,
    pub mode: String,
    pub viewport: LiveViewportSnapshot,
    pub selection: Vec<LiveSelectionItem>,
    pub playback_pending: usize,
    pub following_ai: bool,
}

/// Returns a JSON snapshot of the active viewport geometry and visible objects
/// in back-to-front stack order (for CLI, MCP, Live Bridge, and AI tool calling).
pub fn inspect_viewport_json(
    doc: &crate::data::Document,
    viewport: &crate::context::Viewport,
    include_objects: bool,
) -> Value {
    let wb = viewport.world_bounds();
    let center = viewport.pan();
    let screen = viewport.screen_size();
    let zoom = viewport.zoom();

    let mut visible_count = 0usize;
    let mut fully_inside_count = 0usize;
    let mut objects = Vec::new();

    for id in doc.stack_order() {
        let Some(b) = doc.world_aabb(id) else {
            continue;
        };
        if !b.intersects(wb) {
            continue;
        }
        visible_count += 1;
        let fully_inside =
            b.min.x >= wb.min.x && b.min.y >= wb.min.y && b.max.x <= wb.max.x && b.max.y <= wb.max.y;
        if fully_inside {
            fully_inside_count += 1;
        }
        if include_objects && let Some(obj) = doc.object(id) {
            let kind = doc
                .object_payload_ref(id)
                .map(crate::schema::payload_kind)
                .unwrap_or("unknown");
            objects.push(serde_json::json!({
                "key": obj.key(),
                "name": obj.name(),
                "kind": kind,
                "bounds": [b.min.x, b.min.y, b.max.x, b.max.y],
                "fully_inside": fully_inside,
            }));
        }
    }

    let mut out = serde_json::json!({
        "center": [center.x, center.y],
        "zoom": zoom,
        "screen_size": [screen.x, screen.y],
        "world_bounds": [wb.min.x, wb.min.y, wb.max.x, wb.max.y],
        "world_rect": [wb.min.x, wb.min.y, wb.width(), wb.height()],
        "total_objects": doc.object_count(),
        "visible_count": visible_count,
        "fully_inside_count": fully_inside_count,
        "partially_visible_count": visible_count.saturating_sub(fully_inside_count),
    });
    if include_objects {
        out["objects"] = Value::Array(objects);
    }
    out
}

/// Formats a compact plain-text viewport summary and visible object listing.
pub fn format_viewport_text(
    doc: &crate::data::Document,
    viewport: &crate::context::Viewport,
) -> String {
    let wb = viewport.world_bounds();
    let center = viewport.pan();
    let screen = viewport.screen_size();
    let zoom = viewport.zoom();
    let total = doc.object_count();

    let mut lines = Vec::new();
    let mut visible_count = 0usize;
    let mut obj_lines = Vec::new();
    for id in doc.stack_order() {
        let Some(b) = doc.world_aabb(id) else {
            continue;
        };
        if !b.intersects(wb) {
            continue;
        }
        visible_count += 1;
        let fully_inside =
            b.min.x >= wb.min.x && b.min.y >= wb.min.y && b.max.x <= wb.max.x && b.max.y <= wb.max.y;
        let tag = if fully_inside { "in" } else { "partial" };
        if let Some(obj) = doc.object(id) {
            let kind = doc
                .object_payload_ref(id)
                .map(crate::schema::payload_kind)
                .unwrap_or("unknown");
            obj_lines.push(format!(
                "  [{tag}] {} \"{}\" ({kind}) [{:.0},{:.0}]..[{:.0},{:.0}]",
                obj.key(),
                obj.name(),
                b.min.x,
                b.min.y,
                b.max.x,
                b.max.y
            ));
        }
    }

    lines.push(format!(
        "viewport: bounds=[{:.0},{:.0}]..[{:.0},{:.0}] center=[{:.0},{:.0}] size={:.0}x{:.0} zoom={:.2} screen={:.0}x{:.0} visible={visible_count}/{total}",
        wb.min.x,
        wb.min.y,
        wb.max.x,
        wb.max.y,
        center.x,
        center.y,
        wb.width(),
        wb.height(),
        zoom,
        screen.x,
        screen.y,
    ));
    lines.extend(obj_lines);
    lines.join("\n")
}

/// A single derived cursor choreography step generated client-side from a command batch.
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedCursorStep {
    pub target_world: Vec2,
    pub highlight_bounds: Option<Aabb>,
    pub object_key: Option<String>,
    pub is_created: bool,
    pub action_label: String,
}

fn resolve_single_object(doc: &Document, selector: &str) -> Option<crate::ObjectId> {
    if let Some(id) = doc.object_by_key(selector) {
        return Some(id);
    }
    let matches = crate::schema::resolve_object_reference(doc, selector);
    if matches.len() == 1 {
        Some(matches[0])
    } else {
        None
    }
}

fn object_center_and_bounds(doc: &Document, key: &str) -> Option<(String, Vec2, Aabb)> {
    let id = resolve_single_object(doc, key)?;
    let canon_key = doc.object(id)?.key().to_string();
    let aabb = doc.object_tight_aabb(id).or_else(|| doc.world_aabb(id))?;
    let center = Vec2::new((aabb.min.x + aabb.max.x) * 0.5, (aabb.min.y + aabb.max.y) * 0.5);
    Some((canon_key, center, aabb))
}

fn kind_display_name(kind: &str) -> String {
    match kind {
        "container" | "frame" => "Container".to_string(),
        "text" => "Text".to_string(),
        "path" | "rect" | "rectangle" => "Shape".to_string(),
        "ellipse" => "Ellipse".to_string(),
        "polygon" => "Polygon".to_string(),
        "line" => "Line".to_string(),
        "flow" => "Flow".to_string(),
        "node" => "Node".to_string(),
        "image" => "Image".to_string(),
        "animated_image" => "Animated Image".to_string(),
        "svg" => "SVG".to_string(),
        "markdown" => "Markdown".to_string(),
        "code" | "code_block" => "Code".to_string(),
        "todo_list" => "Todo List".to_string(),
        "scheduled_tasks" => "Schedule".to_string(),
        "bookmark" => "Bookmark".to_string(),
        "ascii_artboard" => "ASCII Artboard".to_string(),
        "comic_grid" => "Comic Grid".to_string(),
        other if other.starts_with("node:") => format!("Node ({})", &other[5..]),
        other => other.to_string(),
    }
}

fn command_create_label(cmd: &Command) -> String {
    match cmd {
        Command::AddPath { .. } => "Create Path".to_string(),
    Command::AddRect { .. } => "Create Rect".to_string(),
        Command::AddEllipse { .. } => "Create Ellipse".to_string(),
        Command::AddPolygon { .. } => "Create Polygon".to_string(),
        Command::AddLine { .. } => "Create Line".to_string(),
        Command::AddFlow { .. } => "Connect Flow".to_string(),
        Command::AddText { .. } => "Create Text".to_string(),
        Command::AddFrame { .. } => "Create Container".to_string(),
        Command::AddNode { kind, .. } => format!("Add {kind}"),
        Command::AddCustomNode { .. } => "Add Custom Node".to_string(),
        Command::AddImage { .. } => "Place Image".to_string(),
        Command::AddAnimatedImage { .. } => "Place Animation".to_string(),
        Command::AddSvg { .. } => "Place SVG".to_string(),
        Command::AddObject { kind, .. } => format!("Create {}", kind_display_name(kind)),
        Command::DuplicateByKeys { .. } | Command::DuplicateNodesWithWires { .. } => {
            "Duplicate".to_string()
        }
        Command::GroupByKeys { .. } | Command::GroupNodesByKeys { .. } => "Group".to_string(),
        Command::ImportShareCode { .. } => "Import Nodes".to_string(),
        Command::Pathfinder { .. } => "Pathfinder".to_string(),
        Command::MakeCompoundPath { .. } => "Compound Path".to_string(),
        Command::OutlineStroke { .. } => "Outline Stroke".to_string(),
        Command::PlaceNodeOnWire { .. } => "Insert Node".to_string(),
        Command::BundleWiresWithReroute { .. } => "Bundle Wires".to_string(),
        _ => "Create".to_string(),
    }
}

fn command_edit_label_and_target(doc: &Document, cmd: &Command) -> Option<(String, Option<String>, Option<Vec2>)> {
    match cmd {
        Command::PatchObject { key, .. } => Some(("Edit".to_string(), Some(key.clone()), None)),
        Command::SetTransform { key, x, y, .. } => {
            let fallback = match (x, y) {
                (Some(px), Some(py)) => Some(Vec2::new(*px, *py)),
                _ => None,
            };
            Some(("Transform".to_string(), Some(key.clone()), fallback))
        }
        Command::MoveByKey { key, x, y } => {
            Some(("Move".to_string(), Some(key.clone()), Some(Vec2::new(*x, *y))))
        }
        Command::SetSize { key, .. } => Some(("Resize".to_string(), Some(key.clone()), None)),
        Command::SetUrl { key, .. } => Some(("Set Link".to_string(), Some(key.clone()), None)),
        Command::RenameByKey { key, .. } => Some(("Rename".to_string(), Some(key.clone()), None)),
        Command::SetParents { changes } => {
            let first = changes.first().map(|c| c.key.clone());
            Some(("Reparent".to_string(), first, None))
        }
        Command::ReplaceImage { key, .. } => {
            Some(("Replace Image".to_string(), Some(key.clone()), None))
        }
        Command::SetFlowEnd { key, .. } => {
            Some(("Adjust Flow".to_string(), Some(key.clone()), None))
        }
        Command::ConnectByKeys { to_key, from_key, .. } => {
            let target = if resolve_single_object(doc, to_key).is_some() {
                to_key.clone()
            } else {
                from_key.clone()
            };
            Some(("Connect Wire".to_string(), Some(target), None))
        }
        Command::RewireByKeys { to_key, .. } => {
            Some(("Rewire".to_string(), Some(to_key.clone()), None))
        }
        Command::DisconnectByKeys { to_key, .. } => {
            Some(("Disconnect".to_string(), Some(to_key.clone()), None))
        }
        Command::AlignByKeys { keys, .. } => {
            Some(("Align".to_string(), keys.first().cloned(), None))
        }
        Command::DistributeByKeys { keys, .. } => {
            Some(("Distribute".to_string(), keys.first().cloned(), None))
        }
        Command::NudgeByKeys { keys, .. } => {
            Some(("Nudge".to_string(), keys.first().cloned(), None))
        }
        Command::ReorderByKeys { keys, .. } => {
            Some(("Reorder".to_string(), keys.first().cloned(), None))
        }
        Command::StackLayout { keys, frame_key, .. } => {
            let target = frame_key.clone().or_else(|| keys.first().cloned());
            Some(("Layout".to_string(), target, None))
        }
        Command::PlaceRelative { key, .. } => {
            Some(("Place".to_string(), Some(key.clone()), None))
        }
        Command::SetComicPanelFill { key, .. } => {
            Some(("Fill Panel".to_string(), Some(key.clone()), None))
        }
        Command::RemoveBlendLayer { key, .. } | Command::ReorderBlendLayer { key, .. } => {
            Some(("Edit Layers".to_string(), Some(key.clone()), None))
        }
        Command::DissolveReroute { key } => {
            Some(("Dissolve Reroute".to_string(), Some(key.clone()), None))
        }
        Command::SetPathFillRule { key, .. }
        | Command::MergePathPoints { key, .. }
        | Command::AlignPathPoints { key, .. }
        | Command::DistributePathPoints { key, .. }
        | Command::TransformPathPoints { key, .. }
        | Command::DeletePathPoints { key, .. }
        | Command::PastePathSubpaths { key, .. } => {
            Some(("Edit Path".to_string(), Some(key.clone()), None))
        }
        Command::SelectByKeys { keys, .. } => {
            Some(("Select".to_string(), keys.first().cloned(), None))
        }
        _ => None,
    }
}

/// Derives client-side cursor choreography steps from an executed command batch.
///
/// Requires zero extra LLM tokens: target positions, highlight bounds, and short action labels
/// are derived purely from `commands`, `results`, and the post-exec [`Document`].
pub fn extract_derived_cursor_steps(
    doc: &Document,
    commands: &[Command],
    results: &[CommandResult],
) -> Vec<DerivedCursorStep> {
    let mut steps = Vec::new();
    for (cmd, res) in commands.iter().zip(results.iter()) {
        match res {
            CommandResult::ObjectCreated { key } => {
                if let Some((canon_key, center, bounds)) = object_center_and_bounds(doc, key) {
                    steps.push(DerivedCursorStep {
                        target_world: center,
                        highlight_bounds: Some(bounds),
                        object_key: Some(canon_key),
                        is_created: true,
                        action_label: command_create_label(cmd),
                    });
                }
            }
            CommandResult::ObjectsCreated { keys } => {
                let label = command_create_label(cmd);
                for key in keys {
                    if let Some((canon_key, center, bounds)) = object_center_and_bounds(doc, key) {
                        steps.push(DerivedCursorStep {
                            target_world: center,
                            highlight_bounds: Some(bounds),
                            object_key: Some(canon_key),
                            is_created: true,
                            action_label: label.clone(),
                        });
                    }
                }
            }
            CommandResult::Ok | CommandResult::Affected { .. } | CommandResult::Changed { .. } => {
                if let Some((label, key_opt, fallback_pos)) = command_edit_label_and_target(doc, cmd)
                {
                    if let Some(key) = key_opt {
                        if key.starts_with('$') {
                            continue;
                        }
                        if let Some((canon_key, center, bounds)) = object_center_and_bounds(doc, &key)
                        {
                            steps.push(DerivedCursorStep {
                                target_world: center,
                                highlight_bounds: Some(bounds),
                                object_key: Some(canon_key),
                                is_created: false,
                                action_label: label,
                            });
                        } else if let Some(pos) = fallback_pos {
                            steps.push(DerivedCursorStep {
                                target_world: pos,
                                highlight_bounds: None,
                                object_key: Some(key),
                                is_created: false,
                                action_label: label,
                            });
                        }
                    } else if let Some(pos) = fallback_pos {
                        steps.push(DerivedCursorStep {
                            target_world: pos,
                            highlight_bounds: None,
                            object_key: None,
                            is_created: false,
                            action_label: label,
                        });
                    }
                }
            }
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Session;
    use std::net::TcpListener;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duckx-live-test-{name}-{}-{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn token_is_32_hex_and_unique() {
        let a = generate_live_token();
        let b = generate_live_token();
        assert_eq!(a.len(), 32);
        assert_eq!(b.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn manifest_discovery_prunes_dead_and_resolves_live() {
        let dir = temp_dir("discovery");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let live_addr = listener.local_addr().unwrap().to_string();

        let live_info = LiveInstanceInfo {
            version: LIVE_PROTOCOL_VERSION,
            instance_id: "inst-live".into(),
            pid: std::process::id(),
            addr: live_addr,
            token: generate_live_token(),
            file_path: Some("C:/Work/Board.duckx".into()),
            title: "Board.duckx".into(),
            started_at_ms: 200,
        };
        let dead_info = LiveInstanceInfo {
            version: LIVE_PROTOCOL_VERSION,
            instance_id: "inst-dead".into(),
            pid: 999999,
            addr: "127.0.0.1:1".into(),
            token: generate_live_token(),
            file_path: None,
            title: "Dead".into(),
            started_at_ms: 100,
        };

        let live_path = write_instance_manifest_in_dir(&dir, &live_info).unwrap();
        let dead_path = write_instance_manifest_in_dir(&dir, &dead_info).unwrap();
        assert!(dead_path.exists());

        let found = list_live_instances_in_dir(&dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].instance_id, "inst-live");
        assert!(!dead_path.exists(), "stale manifest should be pruned");

        let resolved = resolve_live_instance_in_dir(&dir, Some("Board.duckx")).unwrap();
        assert_eq!(resolved.instance_id, "inst-live");

        remove_instance_manifest(&live_path);
        assert!(!live_path.exists());
        let _ = fs::remove_dir_all(&dir);
        drop(listener);
    }

    #[test]
    fn wire_request_and_response_round_trip() {
        let wire = LiveWireRequest {
            token: "abcd".into(),
            request: LiveRequest::Exec {
                commands: vec![],
                atomic: true,
                label: Some("Build header".into()),
                agent_name: Some("Claude".into()),
                color: Some("#f46ba3".into()),
                instant: false,
                strict: true,
            },
        };
        let json = serde_json::to_string(&wire).unwrap();
        let parsed: LiveWireRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.token, "abcd");
        match parsed.request {
            LiveRequest::Exec {
                label,
                atomic,
                color,
                strict,
                ..
            } => {
                assert!(atomic);
                assert!(strict);
                assert_eq!(label.as_deref(), Some("Build header"));
                assert_eq!(color.as_deref(), Some("#f46ba3"));
            }
            _ => panic!("expected Exec"),
        }

        // Legacy payload without `color` / `strict` still deserializes cleanly.
        let legacy: LiveWireRequest = serde_json::from_value(serde_json::json!({
            "token": "abcd",
            "request": { "op": "exec", "commands": [] }
        }))
        .unwrap();
        match legacy.request {
            LiveRequest::Exec { color, strict, .. } => {
                assert!(color.is_none());
                assert!(!strict);
            }
            _ => panic!("expected Exec"),
        }

        let resp = LiveResponse::ok(serde_json::json!({"ok": true}));
        let rjson = serde_json::to_string(&resp).unwrap();
        let rparsed: LiveResponse = serde_json::from_str(&rjson).unwrap();
        assert!(matches!(rparsed, LiveResponse::Ok { .. }));

        // Legacy Inspect payload without `width`/`height` still deserializes cleanly.
        let legacy_inspect: LiveWireRequest = serde_json::from_value(serde_json::json!({
            "token": "abcd",
            "request": { "op": "inspect", "mode": "summary" }
        }))
        .unwrap();
        match legacy_inspect.request {
            LiveRequest::Inspect { width, height, .. } => {
                assert!(width.is_none());
                assert!(height.is_none());
            }
            _ => panic!("expected Inspect"),
        }

        // Legacy Tx payload without `tag` still deserializes cleanly.
        let legacy_tx: LiveWireRequest = serde_json::from_value(serde_json::json!({
            "token": "abcd",
            "request": { "op": "tx", "action": "undo" }
        }))
        .unwrap();
        match legacy_tx.request {
            LiveRequest::Tx { action, tag } => {
                assert_eq!(action, "undo");
                assert!(tag.is_none());
            }
            _ => panic!("expected Tx"),
        }
    }

    #[test]
    fn derived_cursor_steps_extract_created_and_edited_targets() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let cmds: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_frame", "name": "Card", "x": 100.0, "y": 50.0, "width": 200.0, "height": 120.0, "as": "card" },
            { "cmd": "add_text", "name": "Title", "text": "Hello", "x": 120.0, "y": 70.0, "width": 160.0, "as": "title" },
            { "cmd": "rename_by_key", "key": "$card", "name": "Header Card" }
        ]))
        .unwrap();
        let results = session.dispatch_batch(cmds.clone()).unwrap();
        let steps = extract_derived_cursor_steps(session.document(), &cmds, &results);
        assert_eq!(steps.len(), 2);
        assert!(steps[0].is_created);
        assert_eq!(steps[0].action_label, "Create Container");
        assert!((steps[0].target_world.x - 200.0).abs() < 1.0);
        assert!((steps[0].target_world.y - 110.0).abs() < 1.0);
        assert!(steps[1].is_created);
        assert_eq!(steps[1].action_label, "Create Text");

        let card_key = steps[0].object_key.clone().unwrap();
        let edit_cmds: Vec<Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "rename_by_key", "key": card_key, "name": "Main Card" }
        ]))
        .unwrap();
        let edit_results = session.dispatch_batch(edit_cmds.clone()).unwrap();
        let edit_steps = extract_derived_cursor_steps(session.document(), &edit_cmds, &edit_results);
        assert_eq!(edit_steps.len(), 1);
        assert!(!edit_steps[0].is_created);
        assert_eq!(edit_steps[0].action_label, "Rename");
    }

    #[test]
    fn live_request_render_node_roundtrip() {
        let req = LiveRequest::RenderNode {
            sink: Some("FinalOut".to_string()),
            format: Some("exr".to_string()),
            max_edge: Some(1024),
            include_preview: true,
        };
        let wire = serde_json::to_value(&req).unwrap();
        assert_eq!(wire["op"], "render_node");
        assert_eq!(wire["sink"], "FinalOut");
        assert_eq!(wire["format"], "exr");
        assert_eq!(wire["max_edge"], 1024);
        assert_eq!(wire["include_preview"], true);
        let decoded: LiveRequest = serde_json::from_value(wire).unwrap();
        match decoded {
            LiveRequest::RenderNode {
                sink,
                format,
                max_edge,
                include_preview,
            } => {
                assert_eq!(sink.as_deref(), Some("FinalOut"));
                assert_eq!(format.as_deref(), Some("exr"));
                assert_eq!(max_edge, Some(1024));
                assert!(include_preview);
            }
            _ => panic!("expected RenderNode"),
        }

        // Legacy payload without max_edge defaults to None.
        let legacy: LiveRequest = serde_json::from_value(serde_json::json!({
            "op": "render_node",
            "sink": "Out"
        }))
        .unwrap();
        match legacy {
            LiveRequest::RenderNode { max_edge, .. } => assert_eq!(max_edge, None),
            _ => panic!("expected RenderNode"),
        }
    }

    #[test]
    fn inspect_viewport_json_counts_inside_partial_and_outside_objects() {
        let mut doc = Document::new();
        // Viewport centered at (100, 50), screen 400x200, zoom 1.0 -> [-100, -50]..[300, 150]
        let mut vp = crate::context::Viewport::new(Vec2::new(400.0, 200.0));
        vp.set_pan(Vec2::new(100.0, 50.0));

        // Fully inside
        doc.add_path(
            "Inside",
            crate::data::VectorPath::rectangle(40.0, 40.0, 0.0),
            crate::math::Transform2D {
                translation: Vec2::new(80.0, 30.0),
                ..crate::math::Transform2D::IDENTITY
            },
            None,
        )
        .unwrap();
        // Partially intersecting right edge
        doc.add_path(
            "Partial",
            crate::data::VectorPath::rectangle(100.0, 40.0, 0.0),
            crate::math::Transform2D {
                translation: Vec2::new(260.0, 30.0),
                ..crate::math::Transform2D::IDENTITY
            },
            None,
        )
        .unwrap();
        // Outside viewport
        doc.add_path(
            "Outside",
            crate::data::VectorPath::rectangle(40.0, 40.0, 0.0),
            crate::math::Transform2D {
                translation: Vec2::new(900.0, 900.0),
                ..crate::math::Transform2D::IDENTITY
            },
            None,
        )
        .unwrap();

        let report = inspect_viewport_json(&doc, &vp, true);
        assert_eq!(report["center"], serde_json::json!([100.0, 50.0]));
        assert_eq!(report["world_rect"], serde_json::json!([-100.0, -50.0, 400.0, 200.0]));
        assert_eq!(report["total_objects"], 3);
        assert_eq!(report["visible_count"], 2);
        assert_eq!(report["fully_inside_count"], 1);
        assert_eq!(report["partially_visible_count"], 1);
        assert_eq!(report["objects"].as_array().unwrap().len(), 2);

        let text = format_viewport_text(&doc, &vp);
        assert!(text.contains("visible=2/3"), "{text}");
        assert!(text.contains("[in]"), "{text}");
        assert!(text.contains("[partial]"), "{text}");
    }

    #[test]
    fn live_instance_matches_unsaved_title_with_duckx_extension() {
        let info = LiveInstanceInfo {
            version: LIVE_PROTOCOL_VERSION,
            instance_id: "duckx-1-test".into(),
            pid: 1,
            addr: "127.0.0.1:12345".into(),
            token: "tok".into(),
            file_path: None,
            title: "Untitled".into(),
            started_at_ms: 0,
        };
        assert!(info.matches_target("Untitled"));
        assert!(info.matches_target("Untitled.duckx"));
        assert!(!info.matches_target("Other.duckx"));
    }
}
