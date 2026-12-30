//! Clean-room text-first 2D canvas observation, snapshot diffing, and compact formatters.
//!
//! Designed so non-vision / local AI models can inspect layout geometry, parent-frame
//! margins, viewport visibility, and exact post-edit deltas without capturing screenshots.

use std::collections::{BTreeMap, HashSet};

use crate::data::{Document, Payload};
use crate::live::LiveContextSnapshot;
use crate::math::Aabb;
use crate::schema::{collect_subtree_ids, flows_text, inspect_flows, payload_kind};
use crate::ObjectId;

const EPS: f32 = 0.05;
const BRIEF_MAX_CHARS: usize = 36;

/// Configuration for compact 2D canvas observation formatting.
#[derive(Clone, Debug, PartialEq)]
pub struct ObserveOptions {
    /// Active viewport bounds in world coordinates (used to flag `off_view` objects).
    pub viewport: Option<Aabb>,
    /// Maximum number of unchanged object keys listed inline in a delta summary.
    pub max_unchanged: usize,
    /// Whether to append compact flow relationship lines after objects.
    pub include_flows: bool,
}

impl Default for ObserveOptions {
    fn default() -> Self {
        Self {
            viewport: None,
            max_unchanged: 8,
            include_flows: true,
        }
    }
}

/// Compact per-object observation captured from a [`Document`].
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectObservation {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub parent_key: Option<String>,
    pub bounds: Option<Aabb>,
    pub generation: u64,
    pub brief: Option<String>,
}

/// Lightweight snapshot of a [`Document`] (or subset of objects) for delta comparison.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasSnapshot {
    pub objects: BTreeMap<String, ObjectObservation>,
    pub order: Vec<String>,
    pub node_count: usize,
    pub connection_count: usize,
    pub flow_count: usize,
}

/// Compact description of how a single object changed between two snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectDelta {
    pub key: String,
    pub tags: Vec<String>,
}

/// Diff computed between a pre-edit and post-edit [`CanvasSnapshot`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasDelta {
    pub created: Vec<String>,
    pub modified: Vec<ObjectDelta>,
    pub removed: Vec<ObjectObservation>,
    pub unchanged: Vec<String>,
    pub connections_delta: isize,
}

fn sanitize_snippet(raw: &str, max_chars: usize) -> Option<String> {
    let mut out = String::new();
    let mut last_space = false;
    for ch in raw.chars() {
        let mapped = if ch.is_whitespace() { ' ' } else { ch };
        if mapped == ' ' {
            if out.is_empty() || last_space {
                continue;
            }
            last_space = true;
            out.push(' ');
        } else {
            last_space = false;
            out.push(if mapped == '"' { '\'' } else { mapped });
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return None;
    }
    let count = trimmed.chars().count();
    if count <= max_chars {
        Some(trimmed.to_string())
    } else {
        let keep = max_chars.saturating_sub(1);
        let mut s: String = trimmed.chars().take(keep).collect();
        s.push('…');
        Some(s)
    }
}

fn payload_brief(payload: &Payload) -> Option<String> {
    match payload {
        Payload::Text(t) => sanitize_snippet(&t.content, BRIEF_MAX_CHARS),
        Payload::Markdown(m) => {
            sanitize_snippet(&m.markdown, BRIEF_MAX_CHARS)
                .or_else(|| sanitize_snippet(&m.filename, BRIEF_MAX_CHARS))
        }
        Payload::CodeBlock(c) => {
            let combined = format!("{}:{}", c.language, c.filename);
            sanitize_snippet(&combined, BRIEF_MAX_CHARS)
        }
        Payload::Bookmark(b) => sanitize_snippet(&b.label, BRIEF_MAX_CHARS),
        Payload::Image(img) => Some(format!(
            "{}x{}",
            fmt_coord(img.width),
            fmt_coord(img.height)
        )),
        Payload::Flow(f) => f
            .label
            .as_deref()
            .and_then(|l| sanitize_snippet(l, BRIEF_MAX_CHARS)),
        Payload::TodoList(tl) => {
            let done = tl.tasks.iter().filter(|t| t.completed).count();
            Some(format!("{done}/{} done", tl.tasks.len()))
        }
        _ => None,
    }
}

fn observation_for_id(doc: &Document, id: ObjectId) -> Option<(ObjectObservation, bool, bool)> {
    let obj = doc.object(id)?;
    let payload = doc.object_payload_ref(id)?;
    let is_node = matches!(payload, Payload::Node(_));
    let is_flow = matches!(payload, Payload::Flow(_));
    let kind = match payload {
        Payload::Node(n) => format!("node:{}", n.kind().as_str()),
        other => payload_kind(other).to_string(),
    };
    let parent_key = obj
        .parent()
        .and_then(|pid| doc.object(pid))
        .map(|p| p.key().to_string());
    let obs = ObjectObservation {
        key: obj.key().to_string(),
        name: obj.name().to_string(),
        kind,
        parent_key,
        bounds: doc.object_tight_aabb(id).or_else(|| doc.world_aabb(id)),
        generation: obj.generation(),
        brief: payload_brief(payload),
    };
    Some((obs, is_node, is_flow))
}

impl CanvasSnapshot {
    /// Captures all live objects in stack order from `doc`.
    pub fn capture(doc: &Document) -> Self {
        let mut objects = BTreeMap::new();
        let mut order = Vec::new();
        let mut node_count = 0usize;
        let mut flow_count = 0usize;

        for id in doc.stack_order() {
            let Some((obs, is_node, is_flow)) = observation_for_id(doc, id) else {
                continue;
            };
            if is_node {
                node_count += 1;
            }
            if is_flow {
                flow_count += 1;
            }
            order.push(obs.key.clone());
            objects.insert(obs.key.clone(), obs);
        }

        Self {
            objects,
            order,
            node_count,
            connection_count: doc.connection_count(),
            flow_count,
        }
    }

    /// Captures a specific subset of `ids`, preserving document stack order.
    pub fn capture_ids(doc: &Document, ids: &[ObjectId]) -> Self {
        let wanted: HashSet<ObjectId> = ids.iter().copied().collect();
        let mut objects = BTreeMap::new();
        let mut order = Vec::new();
        let mut node_count = 0usize;
        let mut flow_count = 0usize;

        for id in doc.stack_order() {
            if !wanted.contains(&id) {
                continue;
            }
            let Some((obs, is_node, is_flow)) = observation_for_id(doc, id) else {
                continue;
            };
            if is_node {
                node_count += 1;
            }
            if is_flow {
                flow_count += 1;
            }
            order.push(obs.key.clone());
            objects.insert(obs.key.clone(), obs);
        }

        let connection_count = doc
            .iter_connections()
            .filter(|(_, conn)| {
                wanted.contains(&conn.from_object) || wanted.contains(&conn.to_object)
            })
            .count();

        Self {
            objects,
            order,
            node_count,
            connection_count,
            flow_count,
        }
    }
}

fn fmt_coord(v: f32) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let rounded = v.round();
    if (v - rounded).abs() < EPS {
        let i = rounded as i64;
        format!("{i}")
    } else {
        let s = format!("{v:.1}");
        if s == "-0.0" { "0.0".to_string() } else { s }
    }
}

fn fmt_signed(v: f32) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let rounded = v.round();
    if (v - rounded).abs() < EPS {
        let i = rounded as i64;
        if i > 0 { format!("+{i}") } else { format!("{i}") }
    } else if v > 0.0 {
        format!("+{v:.1}")
    } else {
        format!("{v:.1}")
    }
}

fn aabb_finite(b: Aabb) -> bool {
    b.min.x.is_finite() && b.min.y.is_finite() && b.max.x.is_finite() && b.max.y.is_finite()
}

fn fmt_bounds(b: Aabb) -> String {
    format!(
        "[{},{}]..[{},{}] {}x{}",
        fmt_coord(b.min.x),
        fmt_coord(b.min.y),
        fmt_coord(b.max.x),
        fmt_coord(b.max.y),
        fmt_coord(b.width()),
        fmt_coord(b.height()),
    )
}

/// Computes created, modified, removed, and unchanged objects between two snapshots.
///
/// Compares both `generation` and resolved world `bounds` so children whose parent Frame/Group
/// moved are still reported even when the child's own generation did not bump.
pub fn diff_snapshots(before: &CanvasSnapshot, after: &CanvasSnapshot) -> CanvasDelta {
    let mut created = Vec::new();
    let mut modified = Vec::new();
    let mut unchanged = Vec::new();

    for key in &after.order {
        let Some(curr) = after.objects.get(key) else {
            continue;
        };
        let Some(prev) = before.objects.get(key) else {
            created.push(key.clone());
            continue;
        };

        let mut tags = Vec::new();
        match (prev.bounds, curr.bounds) {
            (Some(pb), Some(cb)) if aabb_finite(pb) && aabb_finite(cb) => {
                let dx = cb.min.x - pb.min.x;
                let dy = cb.min.y - pb.min.y;
                if dx.abs() > EPS || dy.abs() > EPS {
                    tags.push(format!("moved {},{}", fmt_signed(dx), fmt_signed(dy)));
                }
                let dw = cb.width() - pb.width();
                let dh = cb.height() - pb.height();
                if dw.abs() > EPS || dh.abs() > EPS {
                    tags.push(format!(
                        "resized {}x{}->{}x{}",
                        fmt_coord(pb.width()),
                        fmt_coord(pb.height()),
                        fmt_coord(cb.width()),
                        fmt_coord(cb.height())
                    ));
                }
            }
            (None, Some(_)) | (Some(_), None) => {
                tags.push("bounds".to_string());
            }
            _ => {}
        }

        if prev.parent_key != curr.parent_key {
            let new_parent = curr.parent_key.as_deref().unwrap_or("root");
            tags.push(format!("parent={new_parent}"));
        }
        if prev.name != curr.name {
            tags.push("renamed".to_string());
        }
        if tags.is_empty() && (prev.generation != curr.generation || prev.brief != curr.brief) {
            tags.push("edited".to_string());
        }

        if tags.is_empty() {
            unchanged.push(key.clone());
        } else {
            modified.push(ObjectDelta {
                key: key.clone(),
                tags,
            });
        }
    }

    let mut removed = Vec::new();
    for key in &before.order {
        if !after.objects.contains_key(key)
            && let Some(obs) = before.objects.get(key)
        {
            removed.push(obs.clone());
        }
    }

    let connections_delta = after.connection_count as isize - before.connection_count as isize;

    CanvasDelta {
        created,
        modified,
        removed,
        unchanged,
        connections_delta,
    }
}

/// Formats one object observation into a compact, single-line spatial summary.
pub fn format_object_line(
    obs: &ObjectObservation,
    parent_bounds: Option<Aabb>,
    viewport: Option<Aabb>,
) -> String {
    let mut line = format!("{} {:?} ({})", obs.key, obs.name, obs.kind);
    if let Some(b) = obs.bounds {
        line.push(' ');
        line.push_str(&fmt_bounds(b));
    }
    if let Some(pk) = &obs.parent_key {
        if let (Some(pb), Some(b)) = (parent_bounds, obs.bounds)
            && aabb_finite(pb)
            && aabb_finite(b)
        {
            let top = b.min.y - pb.min.y;
            let right = pb.max.x - b.max.x;
            let bottom = pb.max.y - b.max.y;
            let left = b.min.x - pb.min.x;
            line.push_str(&format!(
                " in={pk}(T{},R{},B{},L{})",
                fmt_coord(top),
                fmt_coord(right),
                fmt_coord(bottom),
                fmt_coord(left)
            ));
        } else {
            line.push_str(&format!(" in={pk}"));
        }
    }
    if let Some(vp) = viewport
        && aabb_finite(vp)
        && let Some(b) = obs.bounds
        && aabb_finite(b)
        && !b.intersects(vp)
    {
        line.push_str(" off_view");
    }
    if let Some(br) = &obs.brief {
        line.push_str(&format!(" \"{br}\""));
    }
    line
}

fn parent_bounds_for(
    doc: &Document,
    snap: &CanvasSnapshot,
    obs: &ObjectObservation,
) -> Option<Aabb> {
    let pk = obs.parent_key.as_deref()?;
    snap.objects
        .get(pk)
        .and_then(|p| p.bounds)
        .or_else(|| {
            doc.object_by_key(pk)
                .and_then(|pid| doc.object_tight_aabb(pid).or_else(|| doc.world_aabb(pid)))
        })
}

fn format_snapshot_body(
    doc: &Document,
    snap: &CanvasSnapshot,
    opts: &ObserveOptions,
    header_prefix: &str,
) -> String {
    let mut header = format!("{header_prefix}: {} objects", snap.order.len());
    if snap.node_count > 0 {
        header.push_str(&format!(", {} nodes", snap.node_count));
    }
    if snap.connection_count > 0 {
        header.push_str(&format!(", {} wires", snap.connection_count));
    }
    if snap.flow_count > 0 {
        header.push_str(&format!(", {} flows", snap.flow_count));
    }
    if let Some(vp) = opts.viewport
        && aabb_finite(vp)
    {
        header.push_str(&format!(
            " viewport=[{},{}]..[{},{}]",
            fmt_coord(vp.min.x),
            fmt_coord(vp.min.y),
            fmt_coord(vp.max.x),
            fmt_coord(vp.max.y)
        ));
    }

    let mut lines = Vec::with_capacity(snap.order.len() + 1);
    lines.push(header);
    for key in &snap.order {
        let Some(obs) = snap.objects.get(key) else {
            continue;
        };
        let pb = parent_bounds_for(doc, snap, obs);
        lines.push(format!("- {}", format_object_line(obs, pb, opts.viewport)));
    }
    lines.join("\n")
}

/// Renders a compact, text-first spatial observation of the entire `doc`.
pub fn observe_document_text(doc: &Document, opts: &ObserveOptions) -> String {
    let snap = CanvasSnapshot::capture(doc);
    let mut out = format_snapshot_body(doc, &snap, opts, "canvas");
    if opts.include_flows {
        let ft = flows_text(&inspect_flows(doc));
        let ft_trimmed = ft.trim();
        if !ft_trimmed.is_empty() {
            out.push('\n');
            out.push_str(ft_trimmed);
        }
    }
    out
}

/// Renders a compact observation scoped to `roots` and their descendants, plus touching flows.
pub fn observe_subtree_text(doc: &Document, roots: &[ObjectId], opts: &ObserveOptions) -> String {
    let ids = collect_subtree_ids(doc, roots);
    let snap = CanvasSnapshot::capture_ids(doc, &ids);
    let mut out = format_snapshot_body(doc, &snap, opts, "subtree");
    if opts.include_flows {
        let keys: HashSet<&str> = snap.order.iter().map(String::as_str).collect();
        let flows: Vec<_> = inspect_flows(doc)
            .into_iter()
            .filter(|flow| {
                keys.contains(flow.key.as_str())
                    || matches!(&flow.from, crate::schema::FlowEndInspect::Object { key, .. } if keys.contains(key.as_str()))
                    || matches!(&flow.to, crate::schema::FlowEndInspect::Object { key, .. } if keys.contains(key.as_str()))
            })
            .collect();
        let ft = flows_text(&flows);
        let ft_trimmed = ft.trim();
        if !ft_trimmed.is_empty() {
            out.push('\n');
            out.push_str(ft_trimmed);
        }
    }
    out
}

/// Renders compact observation lines for an explicit list of `ids` (`inspect.get` / `query`).
pub fn observe_ids_text(doc: &Document, ids: &[ObjectId], opts: &ObserveOptions) -> String {
    let snap = CanvasSnapshot::capture_ids(doc, ids);
    if snap.order.is_empty() {
        return "objects: 0".to_string();
    }
    let mut lines = Vec::with_capacity(snap.order.len() + 1);
    lines.push(format!("objects: {}", snap.order.len()));
    for key in &snap.order {
        let Some(obs) = snap.objects.get(key) else {
            continue;
        };
        let pb = parent_bounds_for(doc, &snap, obs);
        lines.push(format!("- {}", format_object_line(obs, pb, opts.viewport)));
    }
    lines.join("\n")
}

/// Formats a compact post-exec delta observation comparing `before` against `after_doc`.
pub fn observe_delta_text(
    before: &CanvasSnapshot,
    after_doc: &Document,
    epoch: u64,
    opts: &ObserveOptions,
) -> String {
    let after = CanvasSnapshot::capture(after_doc);
    let delta = diff_snapshots(before, &after);

    let no_obj_changes =
        delta.created.is_empty() && delta.modified.is_empty() && delta.removed.is_empty();
    let mut header = if no_obj_changes && delta.connections_delta == 0 {
        format!(
            "ok epoch={epoch} objects={} (no changes)",
            after.order.len()
        )
    } else {
        format!(
            "ok epoch={epoch} objects={} (+{} ~{} -{})",
            after.order.len(),
            delta.created.len(),
            delta.modified.len(),
            delta.removed.len()
        )
    };
    if delta.connections_delta != 0 {
        let sign = if delta.connections_delta > 0 { "+" } else { "" };
        header.push_str(&format!(
            " wires={} ({sign}{})",
            after.connection_count, delta.connections_delta
        ));
    }

    let mut lines = Vec::new();
    lines.push(header);

    for key in &delta.created {
        if let Some(obs) = after.objects.get(key) {
            let pb = parent_bounds_for(after_doc, &after, obs);
            lines.push(format!("+ {}", format_object_line(obs, pb, opts.viewport)));
        }
    }
    for m in &delta.modified {
        if let Some(obs) = after.objects.get(&m.key) {
            let pb = parent_bounds_for(after_doc, &after, obs);
            lines.push(format!(
                "~ {} [{}]",
                format_object_line(obs, pb, opts.viewport),
                m.tags.join(", ")
            ));
        }
    }
    for r in &delta.removed {
        lines.push(format!("- {} {:?} ({})", r.key, r.name, r.kind));
    }
    if !delta.unchanged.is_empty() {
        let limit = opts.max_unchanged.max(1);
        let shown: Vec<&str> = delta
            .unchanged
            .iter()
            .take(limit)
            .map(String::as_str)
            .collect();
        let mut line = format!("unchanged({}): {}", delta.unchanged.len(), shown.join(", "));
        if delta.unchanged.len() > limit {
            line.push_str(&format!(", +{} more", delta.unchanged.len() - limit));
        }
        lines.push(line);
    }

    lines.join("\n")
}

/// Formats a [`LiveContextSnapshot`] into a concise multi-line text summary.
pub fn format_live_context_text(ctx: &LiveContextSnapshot) -> String {
    let vp = &ctx.viewport;
    let mut lines = vec![
        format!(
            "live {} {:?} epoch={} dirty={} objects={} visible={} tool={} mode={}",
            ctx.instance_id,
            ctx.title,
            ctx.epoch,
            ctx.dirty,
            ctx.object_count,
            ctx.visible_object_count,
            ctx.tool,
            ctx.mode
        ),
        format!(
            "viewport: [{},{}]..[{},{}] center=[{},{}] zoom={:.2} screen={}x{}",
            fmt_coord(vp.world_bounds[0]),
            fmt_coord(vp.world_bounds[1]),
            fmt_coord(vp.world_bounds[2]),
            fmt_coord(vp.world_bounds[3]),
            fmt_coord(vp.center[0]),
            fmt_coord(vp.center[1]),
            vp.zoom,
            fmt_coord(vp.screen_size[0]),
            fmt_coord(vp.screen_size[1]),
        ),
    ];

    if ctx.selection.is_empty() {
        lines.push("selection: none".to_string());
    } else {
        lines.push(format!("selection({}):", ctx.selection.len()));
        for item in &ctx.selection {
            let bounds_str = match item.bounds {
                Some([x0, y0, x1, y1]) => format!(
                    " [{},{}]..[{},{}] {}x{}",
                    fmt_coord(x0),
                    fmt_coord(y0),
                    fmt_coord(x1),
                    fmt_coord(y1),
                    fmt_coord(x1 - x0),
                    fmt_coord(y1 - y0)
                ),
                None => String::new(),
            };
            lines.push(format!(
                "- {} {:?} ({}){bounds_str}",
                item.key, item.name, item.kind
            ));
        }
    }

    if ctx.playback_pending > 0 || ctx.following_ai {
        lines.push(format!(
            "playback_pending={} following_ai={}",
            ctx.playback_pending, ctx.following_ai
        ));
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Flow, FlowAnchor, FlowEnd, Frame, Text, VectorPath};
    use crate::live::{LiveSelectionItem, LiveViewportSnapshot};
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};
    use crate::session::Session;

    fn at(x: f32, y: f32) -> Transform2D {
        Transform2D {
            translation: Vec2::new(x, y),
            ..Transform2D::IDENTITY
        }
    }

    #[test]
    fn empty_canvas_observation_is_compact() {
        let doc = Document::new();
        let text = observe_document_text(&doc, &ObserveOptions::default());
        assert_eq!(text, "canvas: 0 objects");
    }

    #[test]
    fn observe_reports_margins_overflow_off_view_brief_and_flows() {
        let mut doc = Document::new();
        let card = doc
            .add_frame("Card", Frame::new(300.0, 200.0), at(0.0, 0.0), None)
            .unwrap();
        let mut title = Text::new("Release   Checklist\nItem 1");
        title.width = 220.0;
        let title_id = doc
            .add_text("Title", title, at(20.0, 30.0), Some(card))
            .unwrap();
        let over = doc
            .add_path(
                "OverflowBtn",
                VectorPath::rectangle(100.0, 40.0, 0.0),
                at(240.0, 10.0),
                Some(card),
            )
            .unwrap();
        let far = doc
            .add_path(
                "FarBox",
                VectorPath::rectangle(80.0, 40.0, 0.0),
                at(1200.0, 900.0),
                None,
            )
            .unwrap();
        let mut flow = Flow::new(
            FlowEnd::attached(title_id, FlowAnchor::default()),
            FlowEnd::attached(over, FlowAnchor::default()),
        );
        flow.set_label(Some("triggers"));
        doc.add_flow("f1", flow).unwrap();

        let vp = Aabb {
            min: Vec2::new(-50.0, -50.0),
            max: Vec2::new(600.0, 400.0),
        };
        let text = observe_document_text(
            &doc,
            &ObserveOptions {
                viewport: Some(vp),
                ..Default::default()
            },
        );
        let card_key = doc.object(card).unwrap().key();
        let far_key = doc.object(far).unwrap().key();
        assert!(text.contains("canvas: 5 objects, 1 flows"), "{text}");
        assert!(text.contains(&format!("in={card_key}(T30,R60,B")), "{text}");
        assert!(text.contains("\"Release Checklist Item 1\""), "{text}");
        // OverflowBtn extends 40px past right edge of 300px Card (240 + 100 = 340 -> R-40).
        assert!(text.contains(&format!("in={card_key}(T10,R-40,B150,L240)")), "{text}");
        assert!(text.contains(&format!("{far_key} \"FarBox\" (path) [1200,900]..[1280,940] 80x40 off_view")), "{text}");
        assert!(text.contains("\"triggers\""), "{text}");
    }

    #[test]
    fn delta_tracks_create_move_parent_shift_resize_rename_delete_and_unchanged_cap() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let crate::ops::OpResult::Done(frame_id) = session.exec(AddObject {
            name: "Card".into(),
            object: NewObject::Frame(Frame::new(200.0, 120.0)),
            transform: at(0.0, 0.0),
            parent: None,
        }) else {
            panic!("add frame");
        };
        let frame_key = session.document().object(frame_id).unwrap().key().to_string();
        let crate::ops::OpResult::Done(child_id) = session.exec(AddObject {
            name: "Child".into(),
            object: NewObject::Path(VectorPath::rectangle(60.0, 30.0, 0.0)),
            transform: at(20.0, 20.0),
            parent: Some(frame_id),
        }) else {
            panic!("add child");
        };
        let child_key = session.document().object(child_id).unwrap().key().to_string();
        let crate::ops::OpResult::Done(drop_id) = session.exec(AddObject {
            name: "Old".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: at(400.0, 0.0),
            parent: None,
        }) else {
            panic!("add old");
        };
        let drop_key = session.document().object(drop_id).unwrap().key().to_string();

        // Add 3 extra untouched boxes to test max_unchanged truncation.
        for i in 0..3 {
            let _ = session.exec(AddObject {
                name: format!("Stay{i}"),
                object: NewObject::Path(VectorPath::rectangle(20.0, 20.0, 0.0)),
                transform: at(600.0 + i as f32 * 30.0, 0.0),
                parent: None,
            });
        }

        let before = CanvasSnapshot::capture(session.document());

        // No-op delta.
        let noop = observe_delta_text(
            &before,
            session.document(),
            session.epoch(),
            &ObserveOptions::default(),
        );
        assert!(noop.contains("(no changes)"), "{noop}");

        // Move frame, shift child too, rename frame, add new box, delete Old.
        let _ = session.dispatch_batch(vec![
            crate::Command::MoveByKey {
                key: frame_key.clone(),
                x: 50.0,
                y: 25.0,
            },
            crate::Command::MoveByKey {
                key: child_key.clone(),
                x: 70.0,
                y: 45.0,
            },
        ]);
        let _ = session.exec(crate::ops::RenameObject {
            id: frame_id,
            name: "HeroCard".into(),
        });
        let _ = session.exec(AddObject {
            name: "NewBox".into(),
            object: NewObject::Path(VectorPath::rectangle(50.0, 50.0, 0.0)),
            transform: at(300.0, 200.0),
            parent: None,
        });
        let _ = session.exec(crate::ops::DeleteObjectIds { ids: vec![drop_id] });

        let text = observe_delta_text(
            &before,
            session.document(),
            session.epoch(),
            &ObserveOptions {
                max_unchanged: 2,
                ..Default::default()
            },
        );
        assert!(text.contains("(+1 ~2 -1)"), "{text}");
        assert!(text.contains("+ "), "{text}");
        assert!(text.contains("\"NewBox\""), "{text}");
        assert!(text.contains(&format!("~ {frame_key} \"HeroCard\"")), "{text}");
        assert!(text.contains("moved +50,+25"), "{text}");
        assert!(text.contains("renamed"), "{text}");
        // Child shifted in world space purely because its parent moved.
        assert!(text.contains(&format!("~ {child_key} \"Child\"")), "{text}");
        assert!(text.contains(&format!("- {drop_key} \"Old\" (path)")), "{text}");
        assert!(text.contains("unchanged(3):") && text.contains("+1 more"), "{text}");
    }

    #[test]
    fn format_live_context_text_includes_viewport_and_selection() {
        let ctx = LiveContextSnapshot {
            instance_id: "duckx-1-abcd".into(),
            pid: 42,
            file_path: Some("board.duckx".into()),
            title: "board.duckx".into(),
            epoch: 9,
            dirty: true,
            object_count: 1,
            visible_object_count: 1,
            tool: "select".into(),
            mode: "Idle".into(),
            viewport: LiveViewportSnapshot {
                center: [100.0, 50.0],
                zoom: 1.25,
                screen_size: [1280.0, 720.0],
                world_bounds: [-540.0, -310.0, 740.0, 410.0],
            },
            selection: vec![LiveSelectionItem {
                key: "k1".into(),
                name: "Card".into(),
                kind: "frame".into(),
                bounds: Some([0.0, 0.0, 300.0, 200.0]),
            }],
            playback_pending: 2,
            following_ai: true,
        };
        let text = format_live_context_text(&ctx);
        assert!(
            text.contains("live duckx-1-abcd \"board.duckx\" epoch=9 dirty=true objects=1"),
            "{text}"
        );
        assert!(text.contains("zoom=1.25 screen=1280x720"), "{text}");
        assert!(text.contains("selection(1):"), "{text}");
        assert!(text.contains("k1 \"Card\" (frame) [0,0]..[300,200] 300x200"), "{text}");
        assert!(text.contains("playback_pending=2 following_ai=true"), "{text}");
    }
}
