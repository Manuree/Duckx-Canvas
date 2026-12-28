//! Clean-room 2D spatial relation graph and semantic ASCII spatial map for non-vision AI models.
//!
//! Zero GUI or rendering dependencies: projects `Document` world bounds and stack order into
//! compact deterministic text and structured JSON describing containment margins, z-order
//! occlusion, directional neighbor gaps/alignment, and a tagged ASCII minimap.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::Serialize;

use crate::ObjectId;
use crate::data::{Document, Payload, is_clip_group, is_vector_illustration_group};
use crate::math::{Aabb, Vec2};
use crate::schema::payload_kind;

const COORD_EPS: f32 = 0.05;
const MIN_MAP_WIDTH: usize = 20;
const MAX_MAP_WIDTH: usize = 120;
const MIN_MAP_HEIGHT: usize = 8;
const MAX_MAP_HEIGHT: usize = 60;

fn fmt_coord(v: f32) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let rounded = v.round();
    if (v - rounded).abs() < COORD_EPS {
        format!("{}", rounded as i64)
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
    if (v - rounded).abs() < COORD_EPS {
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

fn encloses(outer: Aabb, inner: Aabb, tol: f32) -> bool {
    outer.min.x <= inner.min.x + tol
        && outer.min.y <= inner.min.y + tol
        && outer.max.x >= inner.max.x - tol
        && outer.max.y >= inner.max.y - tol
}

fn is_intentional_label_overlay(front: &Payload, back: &Payload, front_box: Aabb, back_box: Aabb, tol: f32) -> bool {
    matches!(back, Payload::Path(_) | Payload::Image(_))
        && matches!(front, Payload::Text(_) | Payload::Svg(_))
        && encloses(back_box, front_box, tol)
}

fn is_container(payload: &Payload) -> bool {
    matches!(payload, Payload::Frame(_) | Payload::Group(_))
}

fn is_occlusion_leaf(payload: &Payload) -> bool {
    !matches!(
        payload,
        Payload::Frame(_) | Payload::Group(_) | Payload::Line(_) | Payload::Draw(_) | Payload::Flow(_)
    )
}

fn is_neighbor_item(payload: &Payload) -> bool {
    !matches!(payload, Payload::Line(_) | Payload::Draw(_) | Payload::Flow(_))
}

/// Configuration options for [`analyze_spatial`] and [`analyze_spatial_ids`].
#[derive(Clone, Debug, PartialEq)]
pub struct SpatialOptions {
    pub viewport: Option<Aabb>,
    pub overlap_tolerance: f32,
    pub align_tolerance: f32,
    pub near_align_max: f32,
}

impl Default for SpatialOptions {
    fn default() -> Self {
        Self {
            viewport: None,
            overlap_tolerance: 1.0,
            align_tolerance: 1.0,
            near_align_max: 8.0,
        }
    }
}

/// Parent-child containment with signed margins `[top, right, bottom, left]`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ContainmentRelation {
    pub child_key: String,
    pub child_name: String,
    pub parent_key: String,
    pub parent_name: String,
    pub margins: [f32; 4],
    pub overflows: bool,
}

/// Classification of a z-ordered leaf overlap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OcclusionKind {
    OccludesText,
    Overlap,
}

/// Z-ordered overlap where `front` is drawn above `back` in document stack order.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OcclusionRelation {
    pub front_key: String,
    pub front_name: String,
    pub back_key: String,
    pub back_name: String,
    pub kind: OcclusionKind,
    pub overlap_size: [f32; 2],
    pub back_coverage_pct: u8,
}

/// Cardinal direction for sparse sibling neighbor links.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NeighborAxis {
    RightOf,
    Below,
}

/// Nearest non-overlapping sibling edge-to-edge relationship.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NeighborRelation {
    pub from_key: String,
    pub to_key: String,
    pub axis: NeighborAxis,
    pub gap: f32,
    pub touching: bool,
    pub align_note: String,
}

/// Complete deterministic 2D spatial relation report.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SpatialReport {
    pub objects: usize,
    pub off_view_keys: Vec<String>,
    pub containment: Vec<ContainmentRelation>,
    pub occlusions: Vec<OcclusionRelation>,
    pub neighbors: Vec<NeighborRelation>,
}

impl SpatialReport {
    /// Formats the spatial graph into concise text suitable for non-vision AI models.
    pub fn to_text(&self) -> String {
        if self.containment.is_empty()
            && self.occlusions.is_empty()
            && self.neighbors.is_empty()
            && self.off_view_keys.is_empty()
        {
            return format!("spatial: {} objects (no pairwise relations)", self.objects);
        }

        let mut header = format!("spatial: {} objects", self.objects);
        if !self.off_view_keys.is_empty() {
            header.push_str(&format!(", {} off_view", self.off_view_keys.len()));
        }
        if !self.occlusions.is_empty() {
            header.push_str(&format!(", {} overlaps", self.occlusions.len()));
        }

        let mut lines = vec![header];

        if !self.occlusions.is_empty() {
            lines.push("occlusions:".to_string());
            for o in &self.occlusions {
                let tag = match o.kind {
                    OcclusionKind::OccludesText => "OCCLUDES_TEXT",
                    OcclusionKind::Overlap => "OVERLAPS",
                };
                lines.push(format!(
                    "- {} {tag} {} ({}x{}px, covers {}%, z:front>back)",
                    o.front_key,
                    o.back_key,
                    fmt_coord(o.overlap_size[0]),
                    fmt_coord(o.overlap_size[1]),
                    o.back_coverage_pct
                ));
            }
        }

        if !self.containment.is_empty() {
            lines.push("containment:".to_string());
            for c in &self.containment {
                let verb = if c.overflows { "OVERFLOWS" } else { "INSIDE" };
                lines.push(format!(
                    "- {} {verb} {} (T{},R{},B{},L{})",
                    c.child_key,
                    c.parent_key,
                    fmt_coord(c.margins[0]),
                    fmt_coord(c.margins[1]),
                    fmt_coord(c.margins[2]),
                    fmt_coord(c.margins[3]),
                ));
            }
        }

        if !self.neighbors.is_empty() {
            lines.push("neighbors:".to_string());
            for n in &self.neighbors {
                let dir = match n.axis {
                    NeighborAxis::RightOf => "RIGHT_OF",
                    NeighborAxis::Below => "BELOW",
                };
                if n.touching {
                    lines.push(format!(
                        "- {} -> {}: {dir} TOUCHING {}",
                        n.from_key, n.to_key, n.align_note
                    ));
                } else {
                    lines.push(format!(
                        "- {} -> {}: {dir} gap={} {}",
                        n.from_key,
                        n.to_key,
                        fmt_coord(n.gap),
                        n.align_note
                    ));
                }
            }
        }

        if !self.off_view_keys.is_empty() {
            lines.push(format!("off_view: {}", self.off_view_keys.join(", ")));
        }

        lines.join("\n")
    }
}

struct SpatialEntry {
    parent: Option<ObjectId>,
    key: String,
    name: String,
    payload: Payload,
    aabb: Aabb,
    in_clip_group: bool,
    in_illustration_group: bool,
}

fn align_note_horizontal(a: Aabb, b: Aabb, align_tol: f32) -> String {
    let cy_a = (a.min.y + a.max.y) * 0.5;
    let cy_b = (b.min.y + b.max.y) * 0.5;
    if (a.min.y - b.min.y).abs() <= align_tol {
        "top=0".to_string()
    } else if (cy_a - cy_b).abs() <= align_tol {
        "mid_y=0".to_string()
    } else if (a.max.y - b.max.y).abs() <= align_tol {
        "bot=0".to_string()
    } else {
        format!("dy_top={}", fmt_signed(b.min.y - a.min.y))
    }
}

fn align_note_vertical(a: Aabb, b: Aabb, align_tol: f32) -> String {
    let cx_a = (a.min.x + a.max.x) * 0.5;
    let cx_b = (b.min.x + b.max.x) * 0.5;
    if (a.min.x - b.min.x).abs() <= align_tol {
        "left=0".to_string()
    } else if (cx_a - cx_b).abs() <= align_tol {
        "mid_x=0".to_string()
    } else if (a.max.x - b.max.x).abs() <= align_tol {
        "right=0".to_string()
    } else {
        format!("dx_left={}", fmt_signed(b.min.x - a.min.x))
    }
}

fn build_spatial_report(
    doc: &Document,
    filter: Option<&HashSet<ObjectId>>,
    opts: &SpatialOptions,
) -> SpatialReport {
    let tol = if opts.overlap_tolerance.is_finite() {
        opts.overlap_tolerance.max(0.0)
    } else {
        1.0
    };
    let align_tol = if opts.align_tolerance.is_finite() {
        opts.align_tolerance.max(0.0)
    } else {
        1.0
    };
    let viewport = opts.viewport.filter(|v| aabb_finite(*v));

    let mut entries = Vec::new();
    let mut off_view_keys = Vec::new();
    let mut containment = Vec::new();

    for id in doc.stack_order() {
        if let Some(set) = filter
            && !set.contains(&id)
        {
            continue;
        }
        let Some(obj) = doc.object(id) else {
            continue;
        };
        let Some(payload) = doc.object_payload(id) else {
            continue;
        };
        let Some(aabb) = doc.object_tight_aabb(id).or_else(|| doc.world_aabb(id)) else {
            continue;
        };
        if !aabb_finite(aabb) {
            continue;
        }

        let key = obj.key().to_string();
        let name = obj.name().to_string();
        let parent = obj.parent();

        if let Some(vp) = viewport
            && !aabb.intersects(vp)
        {
            off_view_keys.push(key.clone());
        }

        if let Some(pid) = parent
            && let Some(pobj) = doc.object(pid)
            && let Some(pb) = doc.object_tight_aabb(pid).or_else(|| doc.world_aabb(pid))
            && aabb_finite(pb)
        {
            let top = aabb.min.y - pb.min.y;
            let right = pb.max.x - aabb.max.x;
            let bottom = pb.max.y - aabb.max.y;
            let left = aabb.min.x - pb.min.x;
            let overflows = top < -tol || right < -tol || bottom < -tol || left < -tol;
            containment.push(ContainmentRelation {
                child_key: key.clone(),
                child_name: name.clone(),
                parent_key: pobj.key().to_string(),
                parent_name: pobj.name().to_string(),
                margins: [top, right, bottom, left],
                overflows,
            });
        }

        let in_clip_group = parent.is_some_and(|p| is_clip_group(doc, p));
        let in_illustration_group = parent.is_some_and(|p| is_vector_illustration_group(doc, p));
        entries.push(SpatialEntry {
            parent,
            key,
            name,
            payload,
            aabb,
            in_clip_group,
            in_illustration_group,
        });
    }

    // Z-ordered leaf occlusion checks (entries are in back-to-front stack order).
    let mut occlusions = Vec::new();
    for i in 0..entries.len() {
        let back = &entries[i];
        if !is_occlusion_leaf(&back.payload) || back.in_clip_group {
            continue;
        }
        for front in entries.iter().skip(i + 1) {
            if !is_occlusion_leaf(&front.payload) || front.in_clip_group {
                continue;
            }
            if back.parent != front.parent {
                continue;
            }
            let ox = back.aabb.max.x.min(front.aabb.max.x) - back.aabb.min.x.max(front.aabb.min.x);
            let oy = back.aabb.max.y.min(front.aabb.max.y) - back.aabb.min.y.max(front.aabb.min.y);
            if ox <= tol || oy <= tol {
                continue;
            }
            if is_intentional_label_overlay(
                &front.payload,
                &back.payload,
                front.aabb,
                back.aabb,
                tol,
            ) {
                continue;
            }
            if back.in_illustration_group && front.in_illustration_group {
                continue;
            }
            let back_area = (back.aabb.width() * back.aabb.height()).max(1e-3);
            let pct = ((ox * oy) / back_area * 100.0).round().clamp(0.0, 100.0) as u8;
            let kind = if matches!(back.payload, Payload::Text(_))
                && !matches!(front.payload, Payload::Text(_))
            {
                OcclusionKind::OccludesText
            } else {
                OcclusionKind::Overlap
            };
            occlusions.push(OcclusionRelation {
                front_key: front.key.clone(),
                front_name: front.name.clone(),
                back_key: back.key.clone(),
                back_name: back.name.clone(),
                kind,
                overlap_size: [ox, oy],
                back_coverage_pct: pct,
            });
        }
    }

    // Sparse directional sibling neighbors (nearest RIGHT_OF and BELOW per sibling group).
    let mut by_parent: BTreeMap<Option<u32>, Vec<&SpatialEntry>> = BTreeMap::new();
    for entry in &entries {
        if !is_neighbor_item(&entry.payload) {
            continue;
        }
        let bucket = entry.parent.map(ObjectId::index);
        by_parent.entry(bucket).or_default().push(entry);
    }

    let mut neighbors = Vec::new();
    for group in by_parent.values() {
        for (ia, a) in group.iter().enumerate() {
            let mut best_right: Option<(f32, &SpatialEntry)> = None;
            let mut best_below: Option<(f32, &SpatialEntry)> = None;
            for (ib, b) in group.iter().enumerate() {
                if ia == ib {
                    continue;
                }
                let y_overlap =
                    a.aabb.max.y.min(b.aabb.max.y) - a.aabb.min.y.max(b.aabb.min.y);
                if b.aabb.min.x >= a.aabb.max.x - tol && y_overlap > 0.0 {
                    let gap = (b.aabb.min.x - a.aabb.max.x).max(0.0);
                    if best_right.is_none_or(|(bg, _)| gap < bg) {
                        best_right = Some((gap, *b));
                    }
                }
                let x_overlap =
                    a.aabb.max.x.min(b.aabb.max.x) - a.aabb.min.x.max(b.aabb.min.x);
                if b.aabb.min.y >= a.aabb.max.y - tol && x_overlap > 0.0 {
                    let gap = (b.aabb.min.y - a.aabb.max.y).max(0.0);
                    if best_below.is_none_or(|(bg, _)| gap < bg) {
                        best_below = Some((gap, *b));
                    }
                }
            }
            if let Some((gap, b)) = best_right {
                neighbors.push(NeighborRelation {
                    from_key: a.key.clone(),
                    to_key: b.key.clone(),
                    axis: NeighborAxis::RightOf,
                    gap,
                    touching: gap <= tol,
                    align_note: align_note_horizontal(a.aabb, b.aabb, align_tol),
                });
            }
            if let Some((gap, b)) = best_below {
                neighbors.push(NeighborRelation {
                    from_key: a.key.clone(),
                    to_key: b.key.clone(),
                    axis: NeighborAxis::Below,
                    gap,
                    touching: gap <= tol,
                    align_note: align_note_vertical(a.aabb, b.aabb, align_tol),
                });
            }
        }
    }

    SpatialReport {
        objects: entries.len(),
        off_view_keys,
        containment,
        occlusions,
        neighbors,
    }
}

/// Computes the 2D spatial relation graph across the entire `doc`.
pub fn analyze_spatial(doc: &Document, opts: &SpatialOptions) -> SpatialReport {
    build_spatial_report(doc, None, opts)
}

/// Computes the 2D spatial relation graph restricted to `ids`.
pub fn analyze_spatial_ids(doc: &Document, ids: &[ObjectId], opts: &SpatialOptions) -> SpatialReport {
    let set: HashSet<ObjectId> = ids.iter().copied().collect();
    build_spatial_report(doc, Some(&set), opts)
}

/// Configuration for [`render_ascii_map`] and [`render_ascii_map_ids`].
#[derive(Clone, Debug, PartialEq)]
pub struct MapOptions {
    pub width: usize,
    pub height: usize,
    pub frame_rect: Option<Aabb>,
    pub viewport: Option<Aabb>,
}

impl Default for MapOptions {
    fn default() -> Self {
        Self {
            width: 56,
            height: 20,
            frame_rect: None,
            viewport: None,
        }
    }
}

fn kind_prefix(payload: &Payload) -> &'static str {
    match payload {
        Payload::Frame(_) => "F",
        Payload::Group(_) => "G",
        Payload::Text(_) => "T",
        Payload::Path(_) | Payload::Line(_) | Payload::Draw(_) => "P",
        Payload::Image(_) | Payload::AnimatedImage(_) | Payload::Svg(_) => "I",
        Payload::Node(_) => "N",
        _ => "C",
    }
}

struct MapEntry {
    tag: String,
    key: String,
    name: String,
    kind: String,
    payload: Payload,
    aabb: Aabb,
    is_container: bool,
    parent: Option<ObjectId>,
    in_clip_group: bool,
    in_illustration_group: bool,
}

fn project_to_cell(v: f32, min_w: f32, span_w: f32, cells: usize) -> usize {
    if cells <= 1 {
        return 0;
    }
    let norm = ((v - min_w) / span_w).clamp(0.0, 1.0);
    let idx = (norm * (cells - 1) as f32).round() as usize;
    idx.min(cells - 1)
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    let clean: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = clean.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        trimmed.chars().take(max_chars).collect()
    }
}

fn stamp_text(grid: &mut [Vec<char>], row: usize, col_start: usize, col_end: usize, text: &str) {
    if row >= grid.len() || col_start > col_end {
        return;
    }
    let avail = col_end - col_start + 1;
    let fitted = truncate_chars(text, avail);
    for (offset, ch) in fitted.chars().enumerate() {
        let c = col_start + offset;
        if c < grid[row].len() {
            grid[row][c] = ch;
        }
    }
}

fn draw_box_outline(grid: &mut [Vec<char>], x0: usize, y0: usize, x1: usize, y1: usize) {
    for x in x0..=x1 {
        grid[y0][x] = '-';
        grid[y1][x] = '-';
    }
    for row in grid.iter_mut().take(y1 + 1).skip(y0) {
        row[x0] = '|';
        row[x1] = '|';
    }
    grid[y0][x0] = '+';
    grid[y0][x1] = '+';
    grid[y1][x0] = '+';
    grid[y1][x1] = '+';
}

fn render_map_impl(
    doc: &Document,
    filter: Option<&HashSet<ObjectId>>,
    opts: &MapOptions,
) -> String {
    let w = opts.width.clamp(MIN_MAP_WIDTH, MAX_MAP_WIDTH);
    let h = opts.height.clamp(MIN_MAP_HEIGHT, MAX_MAP_HEIGHT);
    let tol = 1.0f32;

    let mut counters: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut entries: Vec<MapEntry> = Vec::new();
    let mut world_union: Option<Aabb> = None;

    for id in doc.stack_order() {
        if let Some(set) = filter
            && !set.contains(&id)
        {
            continue;
        }
        let Some(obj) = doc.object(id) else {
            continue;
        };
        let Some(payload) = doc.object_payload(id) else {
            continue;
        };
        if matches!(payload, Payload::Flow(_)) {
            continue;
        }
        let Some(aabb) = doc.object_tight_aabb(id).or_else(|| doc.world_aabb(id)) else {
            continue;
        };
        if !aabb_finite(aabb) {
            continue;
        }

        if let Some(rect) = opts.frame_rect.filter(|r| aabb_finite(*r))
            && !aabb.intersects(rect)
        {
            continue;
        }

        let prefix = kind_prefix(&payload);
        let n = counters.entry(prefix).or_insert(0);
        *n += 1;
        let tag = format!("{prefix}{n}");

        world_union = Some(match world_union {
            Some(u) => Aabb {
                min: Vec2::new(u.min.x.min(aabb.min.x), u.min.y.min(aabb.min.y)),
                max: Vec2::new(u.max.x.max(aabb.max.x), u.max.y.max(aabb.max.y)),
            },
            None => aabb,
        });

        let kind = match &payload {
            Payload::Node(node) => format!("node:{}", node.kind().as_str()),
            other => payload_kind(other).to_string(),
        };
        let is_cont = is_container(&payload);
        let parent = obj.parent();
        let in_clip_group = parent.is_some_and(|p| is_clip_group(doc, p));
        let in_illustration_group = parent.is_some_and(|p| is_vector_illustration_group(doc, p));
        entries.push(MapEntry {
            tag,
            key: obj.key().to_string(),
            name: obj.name().to_string(),
            kind,
            payload,
            aabb,
            is_container: is_cont,
            parent,
            in_clip_group,
            in_illustration_group,
        });
    }

    if entries.is_empty() {
        return "map: empty (0 objects)".to_string();
    }

    let proj = if let Some(rect) = opts.frame_rect.filter(|r| aabb_finite(*r)) {
        let sx = rect.width().max(1.0);
        let sy = rect.height().max(1.0);
        Aabb {
            min: rect.min,
            max: Vec2::new(rect.min.x + sx, rect.min.y + sy),
        }
    } else {
        let u = world_union.expect("entries non-empty");
        let pad_x = (u.width() * 0.04).max(1.0);
        let pad_y = (u.height() * 0.04).max(1.0);
        Aabb {
            min: Vec2::new(u.min.x - pad_x, u.min.y - pad_y),
            max: Vec2::new(u.max.x + pad_x, u.max.y + pad_y),
        }
    };

    let span_x = proj.width().max(1.0);
    let span_y = proj.height().max(1.0);
    let mut grid = vec![vec![' '; w]; h];
    let mut leaf_owner: Vec<Vec<Option<usize>>> = vec![vec![None; w]; h];
    let mut overlap_pairs: BTreeSet<(String, String)> = BTreeSet::new();

    let cell_bounds = |aabb: Aabb| -> (usize, usize, usize, usize) {
        let clamped_min_x = aabb.min.x.max(proj.min.x).min(proj.max.x);
        let clamped_max_x = aabb.max.x.max(proj.min.x).min(proj.max.x);
        let clamped_min_y = aabb.min.y.max(proj.min.y).min(proj.max.y);
        let clamped_max_y = aabb.max.y.max(proj.min.y).min(proj.max.y);
        let x0 = project_to_cell(clamped_min_x, proj.min.x, span_x, w);
        let x1 = project_to_cell(clamped_max_x, proj.min.x, span_x, w).max(x0);
        let y0 = project_to_cell(clamped_min_y, proj.min.y, span_y, h);
        let y1 = project_to_cell(clamped_max_y, proj.min.y, span_y, h).max(y0);
        (x0, y0, x1, y1)
    };

    // Pass 1: containers (Frame / Group) in back-to-front order.
    for e in &entries {
        if !e.is_container {
            continue;
        }
        let (x0, y0, x1, y1) = cell_bounds(e.aabb);
        if y1 > y0 && x1 > x0 {
            draw_box_outline(&mut grid, x0, y0, x1, y1);
        }
        let label = format!("[{}:{}]", e.tag, e.name);
        stamp_text(&mut grid, y0, x0, x1, &label);
    }

    // Pass 2: leaf objects in back-to-front order with explicit overlap markers.
    for (idx, e) in entries.iter().enumerate() {
        if e.is_container {
            continue;
        }
        let (x0, y0, x1, y1) = cell_bounds(e.aabb);
        let bw = x1 - x0 + 1;
        let bh = y1 - y0 + 1;

        let mut collided_cells: Vec<(usize, usize)> = Vec::new();
        for (ry, owner_row) in leaf_owner.iter().enumerate().take(y1 + 1).skip(y0) {
            for (rx, owner) in owner_row.iter().enumerate().take(x1 + 1).skip(x0) {
                if let Some(prev_idx) = *owner {
                    let prev = &entries[prev_idx];
                    let same_exempt_group = e.parent == prev.parent
                        && ((e.in_illustration_group && prev.in_illustration_group)
                            || (e.in_clip_group && prev.in_clip_group));
                    if !same_exempt_group
                        && !is_intentional_label_overlay(&e.payload, &prev.payload, e.aabb, prev.aabb, tol)
                    {
                        collided_cells.push((ry, rx));
                        let (a, b) = if prev_idx < idx {
                            (prev.tag.clone(), e.tag.clone())
                        } else {
                            (e.tag.clone(), prev.tag.clone())
                        };
                        overlap_pairs.insert((a, b));
                    }
                }
            }
        }

        if bh >= 3 && bw >= 4 {
            draw_box_outline(&mut grid, x0, y0, x1, y1);
            for row in grid.iter_mut().take(y1).skip(y0 + 1) {
                for cell in row.iter_mut().take(x1).skip(x0 + 1) {
                    *cell = ' ';
                }
            }
            for &(ry, rx) in &collided_cells {
                grid[ry][rx] = '!';
            }
            let inner_text = if bw >= e.tag.len() + 4 {
                format!("{}:{}", e.tag, e.name)
            } else {
                e.tag.clone()
            };
            stamp_text(&mut grid, y0 + 1, x0 + 1, x1 - 1, &inner_text);
        } else {
            let label = if bw >= e.tag.len() + 5 {
                format!("[{}:{}]", e.tag, e.name)
            } else if bw >= e.tag.len() + 2 {
                format!("[{}]", e.tag)
            } else {
                e.tag.clone()
            };
            stamp_text(&mut grid, y0, x0, x1, &label);
            for &(ry, rx) in &collided_cells {
                if ry == y0 && rx < x0 + label.chars().count().min(bw) && grid[ry][rx] != ' ' {
                    grid[ry][rx] = '!';
                } else {
                    grid[ry][rx] = '!';
                }
            }
        }

        for owner_row in leaf_owner.iter_mut().take(y1 + 1).skip(y0) {
            for owner in owner_row.iter_mut().take(x1 + 1).skip(x0) {
                *owner = Some(idx);
            }
        }
    }

    let cw = span_x / w as f32;
    let ch = span_y / h as f32;
    let mut out = Vec::with_capacity(h + entries.len() + 5);
    out.push(format!(
        "map [{},{}]..[{},{}] (grid {w}x{h}, 1 cell ≈ {}x{}px):",
        fmt_coord(proj.min.x),
        fmt_coord(proj.min.y),
        fmt_coord(proj.max.x),
        fmt_coord(proj.max.y),
        fmt_coord(cw),
        fmt_coord(ch),
    ));
    let border = format!("+{}+", "-".repeat(w));
    out.push(border.clone());
    for row in &grid {
        let s: String = row.iter().collect();
        out.push(format!("|{s}|"));
    }
    out.push(border);

    if !overlap_pairs.is_empty() {
        let list: Vec<String> = overlap_pairs
            .iter()
            .map(|(a, b)| format!("{a}<->{b}"))
            .collect();
        out.push(format!("overlaps: {}", list.join(", ")));
    }

    let viewport = opts.viewport.filter(|v| aabb_finite(*v));
    out.push("legend:".to_string());
    for e in &entries {
        let off = if viewport.is_some_and(|vp| !e.aabb.intersects(vp)) {
            " off_view"
        } else {
            ""
        };
        out.push(format!(
            "  {}={} {:?} ({}) [{},{}]..[{},{}]{off}",
            e.tag,
            e.key,
            e.name,
            e.kind,
            fmt_coord(e.aabb.min.x),
            fmt_coord(e.aabb.min.y),
            fmt_coord(e.aabb.max.x),
            fmt_coord(e.aabb.max.y),
        ));
    }

    out.join("\n")
}

/// Renders a semantic ASCII spatial map for the entire `doc`.
pub fn render_ascii_map(doc: &Document, opts: &MapOptions) -> String {
    render_map_impl(doc, None, opts)
}

/// Renders a semantic ASCII spatial map restricted to `ids`.
pub fn render_ascii_map_ids(doc: &Document, ids: &[ObjectId], opts: &MapOptions) -> String {
    let set: HashSet<ObjectId> = ids.iter().copied().collect();
    render_map_impl(doc, Some(&set), opts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Frame, Text, VectorPath};
    use crate::math::Transform2D;

    fn at(x: f32, y: f32) -> Transform2D {
        Transform2D {
            translation: Vec2::new(x, y),
            ..Transform2D::IDENTITY
        }
    }

    #[test]
    fn empty_document_returns_compact_spatial_and_map_messages() {
        let doc = Document::new();
        assert_eq!(
            analyze_spatial(&doc, &SpatialOptions::default()).to_text(),
            "spatial: 0 objects (no pairwise relations)"
        );
        assert_eq!(
            render_ascii_map(&doc, &MapOptions::default()),
            "map: empty (0 objects)"
        );
    }

    #[test]
    fn spatial_reports_containment_overflow_and_aligned_neighbors() {
        let mut doc = Document::new();
        let card = doc
            .add_frame("Card", Frame::new(300.0, 200.0), at(0.0, 0.0), None)
            .unwrap();
        let b1 = doc
            .add_path(
                "LeftBtn",
                VectorPath::rectangle(100.0, 40.0, 0.0),
                at(20.0, 20.0),
                Some(card),
            )
            .unwrap();
        let b2 = doc
            .add_path(
                "RightBtn",
                VectorPath::rectangle(100.0, 40.0, 0.0),
                at(140.0, 20.0),
                Some(card),
            )
            .unwrap();
        let b3 = doc
            .add_path(
                "BelowBtn",
                VectorPath::rectangle(100.0, 40.0, 0.0),
                at(20.0, 90.0),
                Some(card),
            )
            .unwrap();
        let over = doc
            .add_path(
                "WideBox",
                VectorPath::rectangle(80.0, 30.0, 0.0),
                at(260.0, 150.0),
                Some(card),
            )
            .unwrap();

        let report = analyze_spatial(&doc, &SpatialOptions::default());
        let txt = report.to_text();
        let b1_key = doc.object(b1).unwrap().key();
        let b2_key = doc.object(b2).unwrap().key();
        let b3_key = doc.object(b3).unwrap().key();
        let over_key = doc.object(over).unwrap().key();
        let card_key = doc.object(card).unwrap().key();

        assert!(txt.contains(&format!("{b1_key} INSIDE {card_key} (T20,R180,B140,L20)")), "{txt}");
        assert!(txt.contains(&format!("{over_key} OVERFLOWS {card_key} (T150,R-40,B20,L260)")), "{txt}");
        assert!(txt.contains(&format!("{b1_key} -> {b2_key}: RIGHT_OF gap=20 top=0")), "{txt}");
        assert!(txt.contains(&format!("{b1_key} -> {b3_key}: BELOW gap=30 left=0")), "{txt}");
    }

    #[test]
    fn spatial_detects_occludes_text_and_ignores_intentional_label_overlay() {
        // Bad z-order: Path added AFTER Text covers it -> OCCLUDES_TEXT.
        let mut bad = Document::new();
        let mut t = Text::new("Hidden");
        t.width = 100.0;
        let t_id = bad.add_text("Label", t, at(20.0, 20.0), None).unwrap();
        let p_id = bad
            .add_path("Cover", VectorPath::rectangle(140.0, 80.0, 0.0), at(0.0, 0.0), None)
            .unwrap();
        let bad_rep = analyze_spatial(&bad, &SpatialOptions::default());
        assert_eq!(bad_rep.occlusions.len(), 1, "{bad_rep:?}");
        assert_eq!(bad_rep.occlusions[0].kind, OcclusionKind::OccludesText);
        assert_eq!(bad_rep.occlusions[0].front_key, bad.object(p_id).unwrap().key());
        assert_eq!(bad_rep.occlusions[0].back_key, bad.object(t_id).unwrap().key());
        assert!(bad_rep.to_text().contains("OCCLUDES_TEXT"));

        // Good z-order: Text added AFTER enclosing Path -> intentional label, 0 occlusions.
        let mut good = Document::new();
        good.add_path("Btn", VectorPath::rectangle(160.0, 64.0, 8.0), at(0.0, 0.0), None)
            .unwrap();
        let mut lbl = Text::new("Submit");
        lbl.width = 100.0;
        good.add_text("SubmitText", lbl, at(20.0, 12.0), None).unwrap();
        let good_rep = analyze_spatial(&good, &SpatialOptions::default());
        assert!(good_rep.occlusions.is_empty(), "{good_rep:?}");
    }

    #[test]
    fn ascii_map_renders_tags_legend_and_marks_only_real_overlaps() {
        let mut doc = Document::new();
        let card = doc
            .add_frame("Card", Frame::new(400.0, 240.0), at(0.0, 0.0), None)
            .unwrap();
        doc.add_path("Btn", VectorPath::rectangle(160.0, 64.0, 8.0), at(20.0, 20.0), Some(card))
            .unwrap();
        let mut lbl = Text::new("OK");
        lbl.width = 80.0;
        doc.add_text("OkTxt", lbl, at(40.0, 32.0), Some(card))
            .unwrap();

        let clean_map = render_ascii_map(
            &doc,
            &MapOptions {
                width: 48,
                height: 16,
                ..Default::default()
            },
        );
        assert!(clean_map.contains("grid 48x16"), "{clean_map}");
        assert!(clean_map.contains("F1="), "{clean_map}");
        assert!(clean_map.contains("P1="), "{clean_map}");
        assert!(clean_map.contains("T1="), "{clean_map}");
        assert!(!clean_map.contains("overlaps:"), "{clean_map}");

        // Now add an overlapping sibling rectangle and verify `!` and `overlaps:` appear.
        doc.add_path("Clash", VectorPath::rectangle(160.0, 64.0, 0.0), at(100.0, 30.0), Some(card))
            .unwrap();
        let clash_map = render_ascii_map(
            &doc,
            &MapOptions {
                width: 48,
                height: 16,
                ..Default::default()
            },
        );
        assert!(clash_map.contains("overlaps: P1<->P2"), "{clash_map}");
        assert!(clash_map.contains('!'), "{clash_map}");
    }

    #[test]
    fn ascii_map_clamps_dimensions_and_respects_frame_rect() {
        let mut doc = Document::new();
        doc.add_path("Inside", VectorPath::rectangle(80.0, 40.0, 0.0), at(10.0, 10.0), None)
            .unwrap();
        doc.add_path("Outside", VectorPath::rectangle(80.0, 40.0, 0.0), at(900.0, 900.0), None)
            .unwrap();
        let mapped = render_ascii_map(
            &doc,
            &MapOptions {
                width: 5,
                height: 2,
                frame_rect: Some(Aabb {
                    min: Vec2::new(0.0, 0.0),
                    max: Vec2::new(200.0, 100.0),
                }),
                viewport: None,
            },
        );
        assert!(mapped.contains("grid 20x8"), "{mapped}");
        assert!(mapped.contains("\"Inside\""), "{mapped}");
        assert!(!mapped.contains("\"Outside\""), "{mapped}");
    }

    #[test]
    fn vector_illustration_group_uses_tight_bounds_and_suppresses_overlap_noise() {
        let mut session = crate::Session::new(Vec2::new(800.0, 600.0));
        let d = "M 20 80 C 20 20 120 20 120 80 C 120 140 20 140 20 80 Z";
        let commands: Vec<crate::Command> = serde_json::from_value(serde_json::json!([
            { "cmd": "add_path", "name": "Body", "d": d, "x": 10.0, "y": 10.0, "as": "body" },
            { "cmd": "add_path", "name": "Glow", "d": d, "x": 10.0, "y": 10.0, "as": "glow" },
            { "cmd": "add_ellipse", "name": "Eye", "x": 40.0, "y": 40.0, "width": 20.0, "height": 28.0, "as": "eye" },
            { "cmd": "group_by_keys", "name": "Mascot", "keys": ["$body", "$glow", "$eye"] }
        ]))
        .unwrap();
        session.dispatch_batch(commands).unwrap();

        let report = analyze_spatial(session.document(), &SpatialOptions::default());
        assert!(
            report.occlusions.is_empty(),
            "expected no occlusions inside pure vector illustration group, got: {:?}",
            report.occlusions
        );
        assert!(
            report.containment.iter().all(|c| !c.overflows),
            "expected no false OVERFLOWS from Bezier control bounds, got: {:?}",
            report.containment
        );

        let mapped = render_ascii_map(session.document(), &MapOptions::default());
        assert!(
            !mapped.contains("overlaps:") && !mapped.contains('!'),
            "expected clean ASCII map without `!` flood for illustration group:\n{mapped}"
        );

        // Non-illustration group (Path + Text) must still report overlaps.
        let mut mixed = Document::new();
        let g = mixed
            .add_group("Mixed", crate::data::Group::new(140.0, 100.0), at(0.0, 0.0), None)
            .unwrap();
        mixed
            .add_path("Bg", VectorPath::rectangle(120.0, 80.0, 0.0), at(0.0, 0.0), Some(g))
            .unwrap();
        let mut t = Text::new("Hello");
        t.width = 60.0;
        mixed.add_text("Lbl", t, at(10.0, 10.0), Some(g)).unwrap();
        mixed
            .add_path("Over", VectorPath::rectangle(120.0, 80.0, 0.0), at(5.0, 5.0), Some(g))
            .unwrap();
        let mixed_report = analyze_spatial(&mixed, &SpatialOptions::default());
        assert!(!mixed_report.occlusions.is_empty());
        let mixed_map = render_ascii_map(&mixed, &MapOptions::default());
        assert!(mixed_map.contains("overlaps:"), "{mixed_map}");
    }
}
