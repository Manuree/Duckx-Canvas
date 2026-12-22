//! Snapshot snap index and pure queries for smart guides.
//!
//! A gesture builds [`SnapTargets`] once. Each sample asks [`SnapQuery`] for a
//! delta. Nothing here writes a document.

use std::collections::HashSet;

use duckx_geom::snap::{Axis, SnapKind, snap_to_grid};
use duckx_geom::{Point, Rect, Vec2 as Delta};

use crate::data::Document;
use crate::id::ObjectId;
use crate::math::{Aabb, Vec2};
use crate::snap_source::{ObjectSnapGeometry, extract_object_snap_targets_geometry};

/// Hard cap on indexed lines, anchors, and segments for one gesture.
pub const SNAP_TARGET_BUDGET: usize = 20_000;

/// One axis-aligned guide coordinate, sorted by `coord` inside [`SnapTargets`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapLine {
    pub coord: f64,
    pub kind: SnapKind,
    pub source: ObjectId,
    /// Extent of the source on the other axis, so a guide can span that object.
    pub span_min: f64,
    pub span_max: f64,
}

/// A point a dragged anchor or corner can land on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapAnchor {
    pub at: Point,
    pub kind: SnapKind,
    pub source: ObjectId,
}

/// Targets captured at gesture start. `x_lines` and `y_lines` are sorted by coordinate.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapTargets {
    pub x_lines: Vec<SnapLine>,
    pub y_lines: Vec<SnapLine>,
    pub anchors: Vec<SnapAnchor>,
    pub segments: Vec<duckx_geom::snap::SnapSegment>,
    anchor_y_order: Vec<u32>,
}

/// Screen threshold and optional grid lattice, in world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapConfig {
    pub threshold_world: f64,
    pub grid: Option<f64>,
    pub enabled: bool,
    /// Align to object edges / centers / path guides (Smart Guides).
    pub smart_guides: bool,
    /// Snap dragged points onto anchors.
    pub snap_to_point: bool,
}

/// A guide the canvas paints for one winning snap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnapGuideOverlay {
    AlignmentLine {
        axis: Axis,
        coord: f64,
        span_min: f64,
        span_max: f64,
        kind: SnapKind,
    },
    TargetPoint {
        at: Point,
        kind: SnapKind,
    },
}

/// Delta that moves the candidate onto the winning targets, plus the guides for those wins.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapResult {
    pub snapped_delta: Delta,
    pub guides: Vec<SnapGuideOverlay>,
}

impl SnapResult {
    fn identity() -> Self {
        Self {
            snapped_delta: Delta::ZERO,
            guides: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
struct AxisHit {
    delta: f64,
    coord: f64,
    kind: SnapKind,
    span_min: f64,
    span_max: f64,
    marker: Option<Point>,
}

impl SnapTargets {
    /// Builds a sorted index from geometries already ordered nearest-first.
    /// Stops once `budget` lines and anchors have been stored.
    pub fn from_geometries(
        geometries: impl IntoIterator<Item = ObjectSnapGeometry>,
        budget: usize,
    ) -> Self {
        let mut x_lines = Vec::new();
        let mut y_lines = Vec::new();
        let mut anchors = Vec::new();
        let mut count = 0usize;
        for geom in geometries {
            if count >= budget {
                break;
            }
            push_geometry(
                &geom,
                budget,
                &mut count,
                &mut x_lines,
                &mut y_lines,
                &mut anchors,
            );
        }
        finish(x_lines, y_lines, anchors)
    }

    /// Visible objects in `region`, nearest to `focus` first, excluding `exclude`.
    pub fn collect(
        document: &Document,
        region: Aabb,
        focus: Vec2,
        exclude: &[ObjectId],
        budget: usize,
    ) -> Self {
        let excluded: HashSet<ObjectId> = exclude.iter().copied().collect();
        let mut ranked: Vec<(ObjectId, f32)> = document
            .query_viewport(region)
            .into_iter()
            .filter(|id| !excluded.contains(id))
            .map(|id| (id, dist2(document, id, focus)))
            .collect();
        ranked.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut x_lines = Vec::new();
        let mut y_lines = Vec::new();
        let mut anchors = Vec::new();
        let mut count = 0usize;
        for (id, _) in ranked {
            if count >= budget {
                break;
            }
            let Some(geom) = extract_object_snap_targets_geometry(document, id) else {
                continue;
            };
            push_geometry(
                &geom,
                budget,
                &mut count,
                &mut x_lines,
                &mut y_lines,
                &mut anchors,
            );
        }
        finish(x_lines, y_lines, anchors)
    }

    /// Appends additional world-space snap geometries (e.g., unselected sibling contours of
    /// an edited compound path) up to `budget` total entries and re-sorts the index.
    pub fn extend_with_geometries(
        &mut self,
        geometries: impl IntoIterator<Item = ObjectSnapGeometry>,
        budget: usize,
    ) {
        let mut count = self.target_count();
        if count >= budget {
            return;
        }
        let mut x_lines = std::mem::take(&mut self.x_lines);
        let mut y_lines = std::mem::take(&mut self.y_lines);
        let mut anchors = std::mem::take(&mut self.anchors);
        let segments = std::mem::take(&mut self.segments);
        for geom in geometries {
            if count >= budget {
                break;
            }
            push_geometry(
                &geom,
                budget,
                &mut count,
                &mut x_lines,
                &mut y_lines,
                &mut anchors,
            );
        }
        *self = finish(x_lines, y_lines, anchors);
        self.segments = segments;
    }

    pub fn target_count(&self) -> usize {
        self.x_lines.len() + self.y_lines.len() + self.anchors.len() + self.segments.len()
    }
}

fn dist2(document: &Document, id: ObjectId, focus: Vec2) -> f32 {
    let Some(bounds) = document.world_aabb(id) else {
        return f32::MAX;
    };
    let dx = (bounds.min.x + bounds.max.x) * 0.5 - focus.x;
    let dy = (bounds.min.y + bounds.max.y) * 0.5 - focus.y;
    dx * dx + dy * dy
}

fn push_geometry(
    geom: &ObjectSnapGeometry,
    budget: usize,
    count: &mut usize,
    x_lines: &mut Vec<SnapLine>,
    y_lines: &mut Vec<SnapLine>,
    anchors: &mut Vec<SnapAnchor>,
) {
    let x0 = f64::from(geom.tight_aabb.min.x);
    let y0 = f64::from(geom.tight_aabb.min.y);
    let x1 = f64::from(geom.tight_aabb.max.x);
    let y1 = f64::from(geom.tight_aabb.max.y);
    if ![x0, y0, x1, y1].into_iter().all(f64::is_finite) {
        return;
    }
    let mx = (x0 + x1) * 0.5;
    let my = (y0 + y1) * 0.5;
    let lines = [
        (Axis::X, x0, SnapKind::Edge, y0, y1),
        (Axis::X, mx, SnapKind::Center, y0, y1),
        (Axis::X, x1, SnapKind::Edge, y0, y1),
        (Axis::Y, y0, SnapKind::Edge, x0, x1),
        (Axis::Y, my, SnapKind::Center, x0, x1),
        (Axis::Y, y1, SnapKind::Edge, x0, x1),
    ];
    for (axis, coord, kind, span_min, span_max) in lines {
        if *count >= budget {
            return;
        }
        let line = SnapLine {
            coord,
            kind,
            source: geom.id,
            span_min,
            span_max,
        };
        match axis {
            Axis::X => x_lines.push(line),
            Axis::Y => y_lines.push(line),
        }
        *count += 1;
    }
    for anchor in &geom.anchors {
        if *count >= budget {
            return;
        }
        if !anchor.x.is_finite() || !anchor.y.is_finite() {
            continue;
        }
        anchors.push(SnapAnchor {
            at: *anchor,
            kind: SnapKind::Anchor,
            source: geom.id,
        });
        *count += 1;
    }
    for center in &geom.edge_centers {
        if *count >= budget {
            return;
        }
        if !center.x.is_finite() || !center.y.is_finite() {
            continue;
        }
        anchors.push(SnapAnchor {
            at: *center,
            kind: SnapKind::Center,
            source: geom.id,
        });
        *count += 1;
    }
}

fn finish(
    mut x_lines: Vec<SnapLine>,
    mut y_lines: Vec<SnapLine>,
    mut anchors: Vec<SnapAnchor>,
) -> SnapTargets {
    x_lines.sort_by(|a, b| a.coord.total_cmp(&b.coord));
    y_lines.sort_by(|a, b| a.coord.total_cmp(&b.coord));
    anchors.sort_by(|a, b| a.at.x.total_cmp(&b.at.x));
    let mut anchor_y_order: Vec<u32> = (0..anchors.len() as u32).collect();
    anchor_y_order.sort_by(|&i, &j| {
        anchors[i as usize]
            .at
            .y
            .total_cmp(&anchors[j as usize].at.y)
    });
    SnapTargets {
        x_lines,
        y_lines,
        anchors,
        segments: Vec::new(),
        anchor_y_order,
    }
}

/// Pure snap queries. Callers apply `snapped_delta` themselves.
pub struct SnapQuery;

impl SnapQuery {
    pub fn resolve_bounds(candidate: Rect, targets: &SnapTargets, cfg: &SnapConfig) -> SnapResult {
        if !usable(cfg) {
            return SnapResult::identity();
        }
        let min_x = candidate.min_x();
        let max_x = candidate.max_x();
        let min_y = candidate.min_y();
        let max_y = candidate.max_y();
        let x_hit = best_of([
            best_axis(Axis::X, min_x, (min_y, max_y), targets, &[], &[], cfg),
            best_axis(
                Axis::X,
                (min_x + max_x) * 0.5,
                (min_y, max_y),
                targets,
                &[],
                &[],
                cfg,
            ),
            best_axis(Axis::X, max_x, (min_y, max_y), targets, &[], &[], cfg),
        ]);
        let y_hit = best_of([
            best_axis(Axis::Y, min_y, (min_x, max_x), targets, &[], &[], cfg),
            best_axis(
                Axis::Y,
                (min_y + max_y) * 0.5,
                (min_x, max_x),
                targets,
                &[],
                &[],
                cfg,
            ),
            best_axis(Axis::Y, max_y, (min_x, max_x), targets, &[], &[], cfg),
        ]);
        pack(x_hit, y_hit, (min_y, max_y), (min_x, max_x))
    }

    pub fn resolve_point(candidate: Point, targets: &SnapTargets, cfg: &SnapConfig) -> SnapResult {
        Self::resolve_point_with_centers(candidate, targets, &[], &[], cfg, true, true, false)
    }

    /// `extra_anchors` are sibling points that are not in the gesture snapshot.
    /// `lock_aspect` keeps only the stronger axis when both are allowed.
    pub fn resolve_point_with(
        candidate: Point,
        targets: &SnapTargets,
        extra_anchors: &[Point],
        cfg: &SnapConfig,
        allow_x: bool,
        allow_y: bool,
        lock_aspect: bool,
    ) -> SnapResult {
        Self::resolve_point_with_centers(
            candidate,
            targets,
            extra_anchors,
            &[],
            cfg,
            allow_x,
            allow_y,
            lock_aspect,
        )
    }

    /// Resolves a single candidate point against `targets`, sibling `extra_anchors`, and sibling
    /// `extra_centers` (edge midpoints).
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_point_with_centers(
        candidate: Point,
        targets: &SnapTargets,
        extra_anchors: &[Point],
        extra_centers: &[Point],
        cfg: &SnapConfig,
        allow_x: bool,
        allow_y: bool,
        lock_aspect: bool,
    ) -> SnapResult {
        if !usable(cfg) {
            return SnapResult::identity();
        }
        let mut x_hit = allow_x
            .then(|| {
                best_axis(
                    Axis::X,
                    candidate.x,
                    (candidate.y, candidate.y),
                    targets,
                    extra_anchors,
                    extra_centers,
                    cfg,
                )
            })
            .flatten();
        let mut y_hit = allow_y
            .then(|| {
                best_axis(
                    Axis::Y,
                    candidate.y,
                    (candidate.x, candidate.x),
                    targets,
                    extra_anchors,
                    extra_centers,
                    cfg,
                )
            })
            .flatten();
        if lock_aspect {
            match (x_hit, y_hit) {
                (Some(x), Some(y)) if prefer(&y, &x) => x_hit = None,
                (Some(_), Some(_)) => y_hit = None,
                _ => {}
            }
        }
        pack(
            x_hit,
            y_hit,
            (candidate.y, candidate.y),
            (candidate.x, candidate.x),
        )
    }
}

fn usable(cfg: &SnapConfig) -> bool {
    cfg.enabled && cfg.threshold_world.is_finite() && cfg.threshold_world >= 0.0
}

fn pack(
    x_hit: Option<AxisHit>,
    y_hit: Option<AxisHit>,
    y_span: (f64, f64),
    x_span: (f64, f64),
) -> SnapResult {
    let mut guides = Vec::new();
    let dx = x_hit.map(|hit| hit.delta).unwrap_or(0.0);
    let dy = y_hit.map(|hit| hit.delta).unwrap_or(0.0);
    if let Some(hit) = x_hit {
        push_guide(&mut guides, Axis::X, y_span, hit);
    }
    if let Some(hit) = y_hit {
        push_guide(&mut guides, Axis::Y, x_span, hit);
    }
    SnapResult {
        snapped_delta: Delta::new(dx, dy),
        guides,
    }
}

fn push_guide(
    guides: &mut Vec<SnapGuideOverlay>,
    axis: Axis,
    candidate_span: (f64, f64),
    hit: AxisHit,
) {
    let (span_min, span_max) = expand_span(
        candidate_span.0,
        candidate_span.1,
        hit.span_min,
        hit.span_max,
    );
    guides.push(SnapGuideOverlay::AlignmentLine {
        axis,
        coord: hit.coord,
        span_min,
        span_max,
        kind: hit.kind,
    });
    if let Some(at) = hit.marker {
        guides.push(SnapGuideOverlay::TargetPoint { at, kind: hit.kind });
    }
}

fn expand_span(a0: f64, a1: f64, b0: f64, b1: f64) -> (f64, f64) {
    let lo = a0.min(a1).min(b0).min(b1);
    let hi = a0.max(a1).max(b0).max(b1);
    if hi - lo >= 1.0 {
        (lo, hi)
    } else {
        let mid = (lo + hi) * 0.5;
        (mid - 12.0, mid + 12.0)
    }
}

fn best_of(hits: [Option<AxisHit>; 3]) -> Option<AxisHit> {
    let mut best: Option<AxisHit> = None;
    for hit in hits.into_iter().flatten() {
        if best.as_ref().is_none_or(|current| prefer(&hit, current)) {
            best = Some(hit);
        }
    }
    best
}

fn best_axis(
    axis: Axis,
    probe: f64,
    other_span: (f64, f64),
    targets: &SnapTargets,
    extra_anchors: &[Point],
    extra_centers: &[Point],
    cfg: &SnapConfig,
) -> Option<AxisHit> {
    if !probe.is_finite() {
        return None;
    }
    let tol = cfg.threshold_world;
    let mut best: Option<AxisHit> = None;
    if cfg.smart_guides {
        let lines = match axis {
            Axis::X => targets.x_lines.as_slice(),
            Axis::Y => targets.y_lines.as_slice(),
        };
        let start = lines.partition_point(|line| line.coord < probe - tol);
        for line in lines[start..]
            .iter()
            .take_while(|line| line.coord <= probe + tol)
        {
            offer(
                &mut best,
                AxisHit {
                    delta: line.coord - probe,
                    coord: line.coord,
                    kind: line.kind,
                    span_min: line.span_min,
                    span_max: line.span_max,
                    marker: None,
                },
            );
        }
    }
    if cfg.snap_to_point || cfg.smart_guides {
        match axis {
            Axis::X => {
                let start = targets
                    .anchors
                    .partition_point(|anchor| anchor.at.x < probe - tol);
                for anchor in targets.anchors[start..]
                    .iter()
                    .take_while(|anchor| anchor.at.x <= probe + tol)
                {
                    offer(
                        &mut best,
                        AxisHit {
                            delta: anchor.at.x - probe,
                            coord: anchor.at.x,
                            kind: anchor.kind,
                            span_min: anchor.at.y,
                            span_max: anchor.at.y,
                            marker: cfg.snap_to_point.then_some(anchor.at),
                        },
                    );
                }
            }
            Axis::Y => {
                let start = targets
                    .anchor_y_order
                    .partition_point(|&index| targets.anchors[index as usize].at.y < probe - tol);
                for &index in targets.anchor_y_order[start..]
                    .iter()
                    .take_while(|&index| targets.anchors[*index as usize].at.y <= probe + tol)
                {
                    let anchor = targets.anchors[index as usize];
                    offer(
                        &mut best,
                        AxisHit {
                            delta: anchor.at.y - probe,
                            coord: anchor.at.y,
                            kind: anchor.kind,
                            span_min: anchor.at.x,
                            span_max: anchor.at.x,
                            marker: cfg.snap_to_point.then_some(anchor.at),
                        },
                    );
                }
            }
        }
        for (extras, kind) in [
            (extra_anchors, SnapKind::Anchor),
            (extra_centers, SnapKind::Center),
        ] {
            for extra in extras {
                let coord = match axis {
                    Axis::X => extra.x,
                    Axis::Y => extra.y,
                };
                if (coord - probe).abs() > tol {
                    continue;
                }
                let (span_min, span_max) = match axis {
                    Axis::X => (extra.y, extra.y),
                    Axis::Y => (extra.x, extra.x),
                };
                offer(
                    &mut best,
                    AxisHit {
                        delta: coord - probe,
                        coord,
                        kind,
                        span_min,
                        span_max,
                        marker: cfg.snap_to_point.then_some(*extra),
                    },
                );
            }
        }
    }
    if let Some(spacing) = cfg
        .grid
        .filter(|spacing| spacing.is_finite() && *spacing > 0.0)
    {
        let snapped = snap_to_grid(probe, spacing, 0.0);
        let delta = snapped - probe;
        if delta.abs() <= tol {
            offer(
                &mut best,
                AxisHit {
                    delta,
                    coord: snapped,
                    kind: SnapKind::Grid,
                    span_min: other_span.0,
                    span_max: other_span.1,
                    marker: None,
                },
            );
        }
    }
    best
}

fn offer(best: &mut Option<AxisHit>, hit: AxisHit) {
    if best.as_ref().is_none_or(|current| prefer(&hit, current)) {
        *best = Some(hit);
    }
}

/// Closer delta wins. Equal distance prefers Anchor over Edge/Center over Grid.
fn prefer(next: &AxisHit, current: &AxisHit) -> bool {
    let next_d = next.delta.abs();
    let current_d = current.delta.abs();
    if (next_d - current_d).abs() <= 1e-6 {
        rank(next.kind) < rank(current.kind)
    } else {
        next_d < current_d
    }
}

fn rank(kind: SnapKind) -> u8 {
    match kind {
        SnapKind::Anchor => 0,
        SnapKind::Edge | SnapKind::Center | SnapKind::Path | SnapKind::Guide => 1,
        SnapKind::Grid => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{PathPoint, VectorPath};
    use crate::math::Transform2D;

    fn id(index: u32) -> ObjectId {
        ObjectId::from_parts(index, 1).unwrap()
    }

    fn box_geom(index: u32, x: f32, y: f32, w: f32, h: f32) -> ObjectSnapGeometry {
        ObjectSnapGeometry {
            id: id(index),
            tight_aabb: Aabb {
                min: Vec2::new(x, y),
                max: Vec2::new(x + w, y + h),
            },
            anchors: vec![Point::new(f64::from(x), f64::from(y))],
            edge_centers: Vec::new(),
            segments: Vec::new(),
        }
    }

    fn cfg(threshold: f64, grid: Option<f64>) -> SnapConfig {
        SnapConfig {
            threshold_world: threshold,
            grid,
            enabled: true,
            smart_guides: true,
            snap_to_point: true,
        }
    }

    fn x_kind(result: &SnapResult) -> Option<SnapKind> {
        result.guides.iter().find_map(|guide| match guide {
            SnapGuideOverlay::AlignmentLine {
                axis: Axis::X,
                kind,
                ..
            } => Some(*kind),
            _ => None,
        })
    }

    #[test]
    fn resolve_bounds_snaps_a_left_edge_to_a_right_edge() {
        let targets = SnapTargets::from_geometries([box_geom(1, 0.0, 0.0, 100.0, 10.0)], 100);
        let candidate = Rect::new(100.4, 80.0, 140.0, 100.0);
        let result = SnapQuery::resolve_bounds(candidate, &targets, &cfg(1.0, None));
        assert!((result.snapped_delta.x - -0.4).abs() < 1e-9);
        assert!(result.snapped_delta.y.abs() < 1e-9);
        assert_eq!(x_kind(&result), Some(SnapKind::Edge));
        assert!(result.guides.iter().any(|guide| matches!(
            guide,
            SnapGuideOverlay::AlignmentLine {
                axis: Axis::X,
                coord,
                ..
            } if (*coord - 100.0).abs() < 1e-9
        )));
    }

    #[test]
    fn nearest_in_range_line_wins_among_a_long_sorted_index() {
        let geometries = (0..200).map(|i| {
            let mut geom = box_geom(i, i as f32 * 10.0, 0.0, 1.0, 1.0);
            geom.anchors.clear();
            geom
        });
        let targets = SnapTargets::from_geometries(geometries, 20_000);
        let candidate = Rect::new(1000.2, 40.0, 1002.2, 50.0);
        let result = SnapQuery::resolve_bounds(candidate, &targets, &cfg(0.5, None));
        assert!(
            (result.snapped_delta.x - -0.2).abs() < 1e-9,
            "delta {}",
            result.snapped_delta.x
        );
        assert_eq!(x_kind(&result), Some(SnapKind::Edge));
    }

    #[test]
    fn snap_priority_is_anchor_then_edge_then_grid() {
        let mut edge = box_geom(1, 0.0, 0.0, 20.0, 4.0);
        edge.anchors.clear();
        let edge_targets = SnapTargets::from_geometries([edge], 100);
        let on_ten = Rect::new(10.0, 40.0, 18.0, 48.0);
        let edge_vs_grid = SnapQuery::resolve_bounds(on_ten, &edge_targets, &cfg(1.0, Some(10.0)));
        assert!(edge_vs_grid.snapped_delta.x.abs() < 1e-9);
        assert_eq!(x_kind(&edge_vs_grid), Some(SnapKind::Center));

        let mut anchored = box_geom(2, 0.0, 0.0, 20.0, 4.0);
        anchored.anchors = vec![Point::new(10.0, 80.0)];
        let anchored_targets = SnapTargets::from_geometries([anchored], 100);
        let anchor_wins =
            SnapQuery::resolve_bounds(on_ten, &anchored_targets, &cfg(1.0, Some(10.0)));
        assert!(anchor_wins.snapped_delta.x.abs() < 1e-9);
        assert_eq!(x_kind(&anchor_wins), Some(SnapKind::Anchor));

        let far = box_geom(3, 0.0, 0.0, 1.0, 1.0);
        let far_targets = SnapTargets::from_geometries([far], 100);
        let grid_only = SnapQuery::resolve_bounds(
            Rect::new(10.4, 40.0, 14.0, 44.0),
            &far_targets,
            &cfg(1.0, Some(10.0)),
        );
        assert!((grid_only.snapped_delta.x - -0.4).abs() < 1e-9);
        assert_eq!(x_kind(&grid_only), Some(SnapKind::Grid));
    }

    #[test]
    fn closer_edge_beats_a_farther_anchor() {
        let mut geom = box_geom(1, 0.0, 0.0, 10.0, 4.0);
        geom.anchors = vec![Point::new(12.0, 0.0)];
        let targets = SnapTargets::from_geometries([geom], 100);
        let result =
            SnapQuery::resolve_bounds(Rect::new(10.2, 30.0, 20.0, 34.0), &targets, &cfg(5.0, None));
        assert!((result.snapped_delta.x - -0.2).abs() < 1e-9);
        assert_eq!(x_kind(&result), Some(SnapKind::Edge));
    }

    #[test]
    fn collect_keeps_the_nearest_objects_inside_the_budget() {
        let mut doc = Document::new();
        for i in 0..4 {
            doc.add_path(
                "far",
                VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D {
                    translation: Vec2::new(5_000.0 + i as f32 * 30.0, 0.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        }
        doc.add_path(
            "near",
            VectorPath::rectangle(10.0, 10.0, 0.0),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let region = Aabb {
            min: Vec2::new(-100.0, -100.0),
            max: Vec2::new(6_000.0, 100.0),
        };
        let targets = SnapTargets::collect(&doc, region, Vec2::ZERO, &[], 10);
        assert!(targets.target_count() <= 10);
        assert!(targets.x_lines.iter().any(|line| line.coord.abs() < 1e-6));
        assert!(targets.x_lines.iter().all(|line| line.coord < 100.0));
    }

    #[test]
    fn curved_path_guides_follow_tight_extents_not_the_control_hull() {
        let mut doc = Document::new();
        let path = VectorPath::from_parts(
            vec![
                PathPoint {
                    anchor: Vec2::new(0.0, 0.0),
                    handle_in: None,
                    handle_out: Some(Vec2::new(30.0, 100.0)),
                },
                PathPoint {
                    anchor: Vec2::new(100.0, 0.0),
                    handle_in: Some(Vec2::new(-30.0, 100.0)),
                    handle_out: None,
                },
            ],
            false,
        );
        let id = doc
            .add_path("curve", path, Transform2D::IDENTITY, None)
            .unwrap();
        let tight = doc.object_tight_aabb(id).unwrap();
        assert!(
            tight.max.y < 99.0,
            "control hull reaches y=100, tight max is {}",
            tight.max.y
        );
        let region = Aabb {
            min: Vec2::new(-50.0, -50.0),
            max: Vec2::new(200.0, 200.0),
        };
        let targets = SnapTargets::collect(&doc, region, Vec2::ZERO, &[], SNAP_TARGET_BUDGET);
        let max_y = targets
            .y_lines
            .iter()
            .map(|line| line.coord)
            .fold(f64::MIN, f64::max);
        assert!((max_y - f64::from(tight.max.y)).abs() < 1e-3);
        assert!(
            targets
                .y_lines
                .iter()
                .all(|line| (line.coord - 100.0).abs() > 1.0)
        );
        assert!(
            targets
                .anchors
                .iter()
                .all(|anchor| (anchor.at.y - 100.0).abs() > 1.0)
        );
    }

    #[test]
    fn disabled_config_returns_no_delta() {
        let targets = SnapTargets::from_geometries([box_geom(1, 0.0, 0.0, 10.0, 10.0)], 100);
        let mut off = cfg(2.0, None);
        off.enabled = false;
        let result = SnapQuery::resolve_bounds(Rect::new(10.5, 0.0, 20.0, 10.0), &targets, &off);
        assert_eq!(result.snapped_delta, Delta::ZERO);
        assert!(result.guides.is_empty());
    }

    #[test]
    fn path_edge_midpoints_and_extra_centers_snap_with_anchor_priority() {
        let mut doc = Document::new();
        let path = VectorPath::from_parts(
            vec![
                PathPoint::corner(Vec2::new(0.0, 0.0)),
                PathPoint::corner(Vec2::new(100.0, 40.0)),
                PathPoint::corner(Vec2::new(0.0, 80.0)),
            ],
            false,
        );
        doc.add_path("tri", path, Transform2D::IDENTITY, None)
            .unwrap();
        let region = Aabb {
            min: Vec2::new(-10.0, -10.0),
            max: Vec2::new(120.0, 100.0),
        };
        let targets = SnapTargets::collect(&doc, region, Vec2::ZERO, &[], SNAP_TARGET_BUDGET);
        // Edge 0 midpoint is (50, 20).
        let mid_hit = SnapQuery::resolve_point(Point::new(50.4, 20.3), &targets, &cfg(1.0, None));
        assert!((mid_hit.snapped_delta.x - -0.4).abs() < 1e-9);
        assert!((mid_hit.snapped_delta.y - -0.3).abs() < 1e-9);
        assert_eq!(x_kind(&mid_hit), Some(SnapKind::Center));

        // Vertex (Anchor) wins tie over Center at the same coordinate.
        let tie_res = SnapQuery::resolve_point_with_centers(
            Point::new(50.0, 0.0),
            &targets,
            &[Point::new(50.0, 5.0)],
            &[Point::new(50.0, 20.0)],
            &cfg(1.0, None),
            true,
            true,
            false,
        );
        assert_eq!(x_kind(&tie_res), Some(SnapKind::Anchor));

        // Smart-guides-only aligns to sibling anchors without requiring snap_to_point.
        let mut guides_only = cfg(2.0, None);
        guides_only.snap_to_point = false;
        let align_hit = SnapQuery::resolve_point_with_centers(
            Point::new(51.0, 150.0),
            &targets,
            &[Point::new(50.0, 10.0)],
            &[],
            &guides_only,
            true,
            true,
            false,
        );
        assert!((align_hit.snapped_delta.x - -1.0).abs() < 1e-9);
        assert!(
            !align_hit
                .guides
                .iter()
                .any(|g| matches!(g, SnapGuideOverlay::TargetPoint { .. }))
        );
    }

    #[test]
    fn extend_with_geometries_adds_sorted_lines_and_anchors() {
        let mut targets = SnapTargets::from_geometries(
            [ObjectSnapGeometry {
                id: ObjectId::from_parts(1, 1).unwrap(),
                tight_aabb: Aabb {
                    min: Vec2::new(200.0, 0.0),
                    max: Vec2::new(240.0, 40.0),
                },
                anchors: vec![Point::new(200.0, 0.0), Point::new(240.0, 40.0)],
                edge_centers: vec![Point::new(220.0, 0.0)],
                segments: Vec::new(),
            }],
            SNAP_TARGET_BUDGET,
        );
        targets.extend_with_geometries(
            [ObjectSnapGeometry {
                id: ObjectId::from_parts(2, 1).unwrap(),
                tight_aabb: Aabb {
                    min: Vec2::new(10.0, 20.0),
                    max: Vec2::new(60.0, 80.0),
                },
                anchors: vec![Point::new(10.0, 20.0), Point::new(60.0, 80.0)],
                edge_centers: vec![Point::new(35.0, 20.0)],
                segments: Vec::new(),
            }],
            SNAP_TARGET_BUDGET,
        );
        assert!(targets.x_lines.windows(2).all(|w| w[0].coord <= w[1].coord));
        assert!(targets.y_lines.windows(2).all(|w| w[0].coord <= w[1].coord));
        assert!(targets.anchors.windows(2).all(|w| w[0].at.x <= w[1].at.x));

        // Bounds snap to the extended sibling edge at x = 60.
        let bounds_hit =
            SnapQuery::resolve_bounds(Rect::new(62.0, 20.0, 102.0, 80.0), &targets, &cfg(4.0, None));
        assert!((bounds_hit.snapped_delta.x - -2.0).abs() < 1e-9);
        // Point snaps to the extended sibling edge center at (35, 20).
        let pt_hit = SnapQuery::resolve_point(Point::new(36.0, 21.0), &targets, &cfg(4.0, None));
        assert!((pt_hit.snapped_delta.x - -1.0).abs() < 1e-9);
        assert!((pt_hit.snapped_delta.y - -1.0).abs() < 1e-9);
        assert_eq!(x_kind(&pt_hit), Some(SnapKind::Center));
    }
}
