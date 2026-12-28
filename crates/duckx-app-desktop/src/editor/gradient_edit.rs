//! On-canvas interactive handles for editing Linear, Radial, Conic, Diamond, and Freeform
//! gradients on `Payload::Path`.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use duckx_core::{
    CommittedEdit, EditorMode, FreeformPoint, GradientStop, MAX_FREEFORM_POINTS,
    MIN_FREEFORM_POINTS, ObjectId, Paint, Payload, SetPath, ToolKind, Transform2D, Vec2,
    VectorPath, Viewport,
};
use gpui::{
    AnyElement, Bounds, Context, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point,
    Styled, Window, canvas, div, point, px, quad, size,
};
use gpui_duckx::{GestureKeys, MAX_GRADIENT_STOPS, Theme, to_hsla};

use super::{Editor, TextChrome, ui_color};

const HANDLE_HIT_PX: f32 = 13.0;
const AXIS_HIT_PX: f32 = 9.0;
const RADIAL_RING_SAMPLES: usize = 48;
const CONIC_RING_RADIUS: f32 = 0.45;
const DIAMOND_EDGE_SUBDIVS: usize = 12;
const SNAP_STEP_RAD: f32 = 15.0 * PI / 180.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GradientTarget {
    #[default]
    Fill,
    Stroke,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GradientHandleKind {
    LinearStart,
    LinearEnd,
    RadialCenter,
    RadialRadius,
    RadialFocal,
    ConicCenter,
    ConicAngle,
    DiamondCenter,
    DiamondRadius,
    FreeformPoint(usize),
    Stop(usize),
}

#[derive(Clone, Debug)]
pub(crate) struct GradientDrag {
    pub(crate) id: ObjectId,
    pub(crate) target: GradientTarget,
    pub(crate) handle: GradientHandleKind,
    pub(crate) start_path: VectorPath,
    pub(crate) start_grad_point: Vec2,
    pub(crate) start_radius_angle: f32,
    pub(crate) baseline_stop_index: Option<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct GradientEditState {
    pub(crate) target: GradientTarget,
    pub(crate) selected_stop: Option<(ObjectId, GradientTarget, usize)>,
    pub(crate) radius_angle: f32,
    pub(crate) drag: Option<GradientDrag>,
    pub(crate) picker_closed_at: Option<std::time::Instant>,
}

impl GradientEditState {
    #[allow(dead_code)]
    pub(crate) fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(crate) fn note_picker_closed(&mut self) {
        self.picker_closed_at = Some(std::time::Instant::now());
    }

    pub(crate) fn consume_recent_picker_close(&mut self) -> bool {
        self.picker_closed_at
            .take()
            .is_some_and(|closed| closed.elapsed() < std::time::Duration::from_millis(80))
    }

    pub(crate) fn close_popovers(&mut self) {}

    pub(crate) fn reset(&mut self) {
        self.target = GradientTarget::Fill;
        self.selected_stop = None;
        self.radius_angle = 0.0;
        self.drag = None;
        self.picker_closed_at = None;
    }

    pub(crate) fn set_target(&mut self, target: GradientTarget) {
        if self.target != target {
            self.target = target;
            self.selected_stop = None;
        }
    }
}

/// Matches `duckx-render`'s degenerate bbox fallback (`1.0` when extent `< 1e-4`).
fn paint_box_size(size: Vec2) -> (f64, f64) {
    let w = if size.x.is_finite() && size.x > 1e-4 {
        f64::from(size.x)
    } else {
        1.0
    };
    let h = if size.y.is_finite() && size.y > 1e-4 {
        f64::from(size.y)
    } else {
        1.0
    };
    (w, h)
}

fn grad_to_world(transform: Transform2D, size: Vec2, grad_tf: Option<[f32; 6]>, p: Vec2) -> Vec2 {
    let (nx, ny) = match grad_tf {
        Some([a, b, c, d, e, f]) => {
            let x = f64::from(p.x);
            let y = f64::from(p.y);
            (
                f64::from(a) * x + f64::from(c) * y + f64::from(e),
                f64::from(b) * x + f64::from(d) * y + f64::from(f),
            )
        }
        None => (f64::from(p.x), f64::from(p.y)),
    };
    let (bw, bh) = paint_box_size(size);
    let local = Vec2::new((nx * bw) as f32, (ny * bh) as f32);
    transform.map_point(local, size)
}

fn world_to_grad(
    transform: Transform2D,
    size: Vec2,
    grad_tf: Option<[f32; 6]>,
    world: Vec2,
) -> Option<Vec2> {
    let local = transform.unmap_point(world, size);
    let (bw, bh) = paint_box_size(size);
    let nx = f64::from(local.x) / bw;
    let ny = f64::from(local.y) / bh;
    if !nx.is_finite() || !ny.is_finite() {
        return None;
    }
    let (gx, gy) = match grad_tf {
        Some([a, b, c, d, e, f]) => {
            let (a, b, c, d, e, f) = (
                f64::from(a),
                f64::from(b),
                f64::from(c),
                f64::from(d),
                f64::from(e),
                f64::from(f),
            );
            let det = a * d - b * c;
            if !det.is_finite() || det.abs() < 1e-10 {
                return None;
            }
            let tx = nx - e;
            let ty = ny - f;
            ((d * tx - c * ty) / det, (-b * tx + a * ty) / det)
        }
        None => (nx, ny),
    };
    if gx.is_finite() && gy.is_finite() {
        Some(Vec2::new(gx as f32, gy as f32))
    } else {
        None
    }
}

fn grad_to_screen(
    viewport: Viewport,
    transform: Transform2D,
    size: Vec2,
    grad_tf: Option<[f32; 6]>,
    p: Vec2,
) -> Vec2 {
    viewport.world_to_screen(grad_to_world(transform, size, grad_tf, p))
}

fn screen_to_grad(
    viewport: Viewport,
    transform: Transform2D,
    size: Vec2,
    grad_tf: Option<[f32; 6]>,
    screen: Vec2,
) -> Option<Vec2> {
    world_to_grad(transform, size, grad_tf, viewport.screen_to_world(screen))
}

fn snap_screen_angle_15(anchor_screen: Vec2, cursor_screen: Vec2) -> Vec2 {
    let dx = cursor_screen.x - anchor_screen.x;
    let dy = cursor_screen.y - anchor_screen.y;
    let dist = dx.hypot(dy);
    if !dist.is_finite() || dist < 1e-3 {
        return cursor_screen;
    }
    let snapped = (dy.atan2(dx) / SNAP_STEP_RAD).round() * SNAP_STEP_RAD;
    Vec2::new(
        anchor_screen.x + snapped.cos() * dist,
        anchor_screen.y + snapped.sin() * dist,
    )
}

fn radial_ring_hit(
    screen: Vec2,
    viewport: Viewport,
    transform: Transform2D,
    size: Vec2,
    grad_tf: Option<[f32; 6]>,
    center: Vec2,
    radius: f32,
    tol_px: f32,
) -> bool {
    for i in 0..RADIAL_RING_SAMPLES {
        let a0 = (i as f32 / RADIAL_RING_SAMPLES as f32) * 2.0 * PI;
        let a1 = (((i + 1) % RADIAL_RING_SAMPLES) as f32 / RADIAL_RING_SAMPLES as f32) * 2.0 * PI;
        let p0 = grad_to_screen(
            viewport,
            transform,
            size,
            grad_tf,
            radial_handle_point(center, radius, a0),
        );
        let p1 = grad_to_screen(
            viewport,
            transform,
            size,
            grad_tf,
            radial_handle_point(center, radius, a1),
        );
        if dist_to_segment(screen, p0, p1).0 <= tol_px {
            return true;
        }
    }
    false
}

fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> (f32, f32) {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let len2 = abx * abx + aby * aby;
    if len2 < 1e-8 {
        return ((p.x - a.x).hypot(p.y - a.y), 0.0);
    }
    let t = (((p.x - a.x) * abx + (p.y - a.y) * aby) / len2).clamp(0.0, 1.0);
    let proj_x = a.x + abx * t;
    let proj_y = a.y + aby * t;
    ((p.x - proj_x).hypot(p.y - proj_y), t)
}

fn path_paint(path: &VectorPath, target: GradientTarget) -> Option<&Paint> {
    match target {
        GradientTarget::Fill => path.fill.as_ref(),
        GradientTarget::Stroke => Some(&path.stroke),
    }
}

fn path_paint_mut(path: &mut VectorPath, target: GradientTarget) -> Option<&mut Paint> {
    match target {
        GradientTarget::Fill => path.fill.as_mut(),
        GradientTarget::Stroke => Some(&mut path.stroke),
    }
}

fn is_gradient(paint: &Paint) -> bool {
    paint.is_gradient()
}

fn conic_offset_at(center: Vec2, angle_deg: f32, point: Vec2) -> f32 {
    let theta = (point.y - center.y).atan2(point.x - center.x) - angle_deg.to_radians();
    theta.rem_euclid(TAU) / TAU
}

/// Multiplies two 2D affine matrices `[a, b, c, d, e, f]` where
/// `(x, y) -> (a*x + c*y + e, b*x + d*y + f)`.
fn affine_mul(p: [f32; 6], q: [f32; 6]) -> [f32; 6] {
    [
        p[0] * q[0] + p[2] * q[1],
        p[1] * q[0] + p[3] * q[1],
        p[0] * q[2] + p[2] * q[3],
        p[1] * q[2] + p[3] * q[3],
        p[0] * q[4] + p[2] * q[5] + p[4],
        p[1] * q[4] + p[3] * q[5] + p[5],
    ]
}

/// Reshapes a gradient's 2D affine transform around `center` so `start_pt` maps to `cur_pt`
/// while preserving the perpendicular semi-axis length (elliptical squash/stretch/rotation).
fn reshape_gradient_transform(
    start_tf: Option<[f32; 6]>,
    center: Vec2,
    start_pt: Vec2,
    cur_pt: Vec2,
    shift: bool,
) -> Option<[f32; 6]> {
    let v0x = start_pt.x - center.x;
    let v0y = start_pt.y - center.y;
    let vx = cur_pt.x - center.x;
    let vy = cur_pt.y - center.y;
    let r0 = v0x.hypot(v0y);
    let r = vx.hypot(vy);
    if !r0.is_finite() || !r.is_finite() || r0 < 1e-4 || r < 1e-4 {
        return start_tf;
    }
    let theta0 = v0y.atan2(v0x);
    let mut theta = vy.atan2(vx);
    if shift {
        theta = (theta / SNAP_STEP_RAD).round() * SNAP_STEP_RAD;
    }
    let s = (r / r0).clamp(0.08, 12.0);
    let (s0, c0) = (-theta0).sin_cos();
    let (s1, c1) = theta.sin_cos();
    // A = Rot(theta) * Scale(s, 1.0) * Rot(-theta0)
    let a00 = c1 * (s * c0) - s1 * s0;
    let a01 = c1 * (-s * s0) - s1 * c0;
    let a10 = s1 * (s * c0) + c1 * s0;
    let a11 = s1 * (-s * s0) + c1 * c0;
    let tx = center.x - (a00 * center.x + a01 * center.y);
    let ty = center.y - (a10 * center.x + a11 * center.y);
    let t_local = [a00, a10, a01, a11, tx, ty];
    let base = start_tf.unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let m_new = affine_mul(base, t_local);
    let det = m_new[0] * m_new[3] - m_new[1] * m_new[2];
    if m_new.iter().all(|v| v.is_finite()) && det.is_finite() && det.abs() > 1e-8 {
        Some(m_new)
    } else {
        start_tf
    }
}

fn diamond_corners(center: Vec2, radius: f32, angle_rad: f32) -> [Vec2; 4] {
    [
        radial_handle_point(center, radius, angle_rad),
        radial_handle_point(center, radius, angle_rad + FRAC_PI_2),
        radial_handle_point(center, radius, angle_rad + PI),
        radial_handle_point(center, radius, angle_rad + 3.0 * FRAC_PI_2),
    ]
}

fn diamond_ring_points(center: Vec2, radius: f32, angle_rad: f32) -> Vec<Vec2> {
    let corners = diamond_corners(center, radius, angle_rad);
    let mut pts = Vec::with_capacity(4 * DIAMOND_EDGE_SUBDIVS);
    for k in 0..4 {
        let a = corners[k];
        let b = corners[(k + 1) % 4];
        for s in 0..DIAMOND_EDGE_SUBDIVS {
            let t = s as f32 / DIAMOND_EDGE_SUBDIVS as f32;
            pts.push(Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
        }
    }
    pts
}

fn insert_stop_sorted(stops: &mut Vec<GradientStop>, stop: GradientStop) -> Option<usize> {
    if stops.len() >= MAX_GRADIENT_STOPS {
        return None;
    }
    let clamped = GradientStop::new(stop.offset.clamp(0.0, 1.0), stop.color);
    let mut tagged: Vec<(bool, usize, GradientStop)> = stops
        .drain(..)
        .enumerate()
        .map(|(i, s)| (false, i, s))
        .collect();
    let new_tag = tagged.len();
    tagged.push((true, new_tag, clamped));
    tagged.sort_by(|a, b| a.2.offset.total_cmp(&b.2.offset).then_with(|| a.1.cmp(&b.1)));
    let new_idx = tagged.iter().position(|(is_new, _, _)| *is_new)?;
    *stops = tagged.into_iter().map(|(_, _, s)| s).collect();
    Some(new_idx)
}

fn update_stop_offset_from_baseline(
    baseline_stops: &[GradientStop],
    baseline_idx: usize,
    new_offset: f32,
) -> (Vec<GradientStop>, usize) {
    let mut tagged: Vec<(usize, GradientStop)> = baseline_stops
        .iter()
        .copied()
        .enumerate()
        .map(|(i, mut s)| {
            if i == baseline_idx {
                s.offset = new_offset.clamp(0.0, 1.0);
            }
            (i, s)
        })
        .collect();
    tagged.sort_by(|a, b| a.1.offset.total_cmp(&b.1.offset).then_with(|| a.0.cmp(&b.0)));
    let new_idx = tagged
        .iter()
        .position(|(orig, _)| *orig == baseline_idx)
        .unwrap_or(0);
    (tagged.into_iter().map(|(_, s)| s).collect(), new_idx)
}

fn remove_gradient_stop(path: &mut VectorPath, target: GradientTarget, stop_idx: usize) -> bool {
    let Some(paint) = path_paint_mut(path, target) else {
        return false;
    };
    let stops = match paint {
        Paint::Linear(g) => &mut g.stops,
        Paint::Radial(g) => &mut g.stops,
        Paint::Conic(g) => &mut g.stops,
        Paint::Diamond(g) => &mut g.stops,
        Paint::Freeform(g) => {
            if g.points.len() <= MIN_FREEFORM_POINTS || stop_idx >= g.points.len() {
                return false;
            }
            g.points.remove(stop_idx);
            return true;
        }
        Paint::Solid(_) => return false,
    };
    if stops.len() <= 2 || stop_idx >= stops.len() {
        return false;
    }
    stops.remove(stop_idx);
    true
}

#[allow(clippy::too_many_arguments)]
fn apply_gradient_drag(
    start_path: &VectorPath,
    target: GradientTarget,
    handle: GradientHandleKind,
    baseline_stop_index: Option<usize>,
    start_grad_point: Vec2,
    cur_grad_point: Vec2,
    snapped_grad_point: Option<Vec2>,
    start_radius_angle: f32,
    shift: bool,
    alt: bool,
) -> (VectorPath, Option<usize>, f32) {
    let mut next = start_path.clone();
    let mut next_selected = baseline_stop_index;
    let mut next_angle = start_radius_angle;
    let Some(paint) = path_paint_mut(&mut next, target) else {
        return (next, next_selected, next_angle);
    };
    let delta = Vec2::new(
        cur_grad_point.x - start_grad_point.x,
        cur_grad_point.y - start_grad_point.y,
    );

    match paint {
        Paint::Linear(g) => match handle {
            GradientHandleKind::LinearStart => {
                g.start = if shift {
                    snapped_grad_point.unwrap_or(cur_grad_point)
                } else {
                    cur_grad_point
                };
            }
            GradientHandleKind::LinearEnd => {
                g.end = if shift {
                    snapped_grad_point.unwrap_or(cur_grad_point)
                } else {
                    cur_grad_point
                };
            }
            GradientHandleKind::Stop(_) => {
                if let Some(orig_idx) = baseline_stop_index {
                    let (_, t) = dist_to_segment(cur_grad_point, g.start, g.end);
                    let (stops, new_idx) = update_stop_offset_from_baseline(&g.stops, orig_idx, t);
                    g.stops = stops;
                    next_selected = Some(new_idx);
                }
            }
            _ => {}
        },
        Paint::Radial(g) => match handle {
            GradientHandleKind::RadialCenter => {
                g.center = Vec2::new(g.center.x + delta.x, g.center.y + delta.y);
                g.focal = Vec2::new(g.focal.x + delta.x, g.focal.y + delta.y);
            }
            GradientHandleKind::RadialFocal => {
                let dx = cur_grad_point.x - g.center.x;
                let dy = cur_grad_point.y - g.center.y;
                let max_r = (g.radius * 0.98).max(0.0);
                let dist = dx.hypot(dy);
                if dist > max_r && dist > 1e-6 {
                    let s = max_r / dist;
                    g.focal = Vec2::new(g.center.x + dx * s, g.center.y + dy * s);
                } else {
                    g.focal = cur_grad_point;
                }
            }
            GradientHandleKind::RadialRadius => {
                if alt {
                    g.transform = reshape_gradient_transform(
                        g.transform,
                        g.center,
                        start_grad_point,
                        cur_grad_point,
                        shift,
                    );
                    let sdx = start_grad_point.x - g.center.x;
                    let sdy = start_grad_point.y - g.center.y;
                    if sdx.hypot(sdy) > 1e-4 {
                        next_angle = sdy.atan2(sdx);
                    }
                } else {
                    let dx = cur_grad_point.x - g.center.x;
                    let dy = cur_grad_point.y - g.center.y;
                    let r = dx.hypot(dy).max(0.01);
                    let mut angle = if r > 1e-4 {
                        dy.atan2(dx)
                    } else {
                        start_radius_angle
                    };
                    if shift {
                        angle = (angle / SNAP_STEP_RAD).round() * SNAP_STEP_RAD;
                    }
                    g.radius = r;
                    next_angle = angle;
                    // Keep focal inside the updated radius.
                    let fdx = g.focal.x - g.center.x;
                    let fdy = g.focal.y - g.center.y;
                    let fdist = fdx.hypot(fdy);
                    let max_r = r * 0.98;
                    if fdist > max_r && fdist > 1e-6 {
                        let s = max_r / fdist;
                        g.focal = Vec2::new(g.center.x + fdx * s, g.center.y + fdy * s);
                    }
                }
            }
            GradientHandleKind::Stop(_) => {
                if let Some(orig_idx) = baseline_stop_index {
                    let r_end = Vec2::new(
                        g.center.x + start_radius_angle.cos() * g.radius,
                        g.center.y + start_radius_angle.sin() * g.radius,
                    );
                    let (_, t) = dist_to_segment(cur_grad_point, g.center, r_end);
                    let (stops, new_idx) = update_stop_offset_from_baseline(&g.stops, orig_idx, t);
                    g.stops = stops;
                    next_selected = Some(new_idx);
                }
            }
            _ => {}
        },
        Paint::Conic(g) => match handle {
            GradientHandleKind::ConicCenter => {
                g.center = Vec2::new(g.center.x + delta.x, g.center.y + delta.y);
            }
            GradientHandleKind::ConicAngle => {
                if alt {
                    g.transform = reshape_gradient_transform(
                        g.transform,
                        g.center,
                        start_grad_point,
                        cur_grad_point,
                        shift,
                    );
                } else {
                    let dx = cur_grad_point.x - g.center.x;
                    let dy = cur_grad_point.y - g.center.y;
                    if dx.hypot(dy) > 1e-4 {
                        let mut angle_rad = dy.atan2(dx);
                        if shift {
                            angle_rad = (angle_rad / SNAP_STEP_RAD).round() * SNAP_STEP_RAD;
                        }
                        g.angle = angle_rad.to_degrees().rem_euclid(360.0);
                    }
                }
            }
            GradientHandleKind::Stop(_) => {
                if let Some(orig_idx) = baseline_stop_index {
                    let t = conic_offset_at(g.center, g.angle, cur_grad_point);
                    let (stops, new_idx) = update_stop_offset_from_baseline(&g.stops, orig_idx, t);
                    g.stops = stops;
                    next_selected = Some(new_idx);
                }
            }
            _ => {}
        },
        Paint::Diamond(g) => match handle {
            GradientHandleKind::DiamondCenter => {
                g.center = Vec2::new(g.center.x + delta.x, g.center.y + delta.y);
            }
            GradientHandleKind::DiamondRadius => {
                if alt {
                    g.transform = reshape_gradient_transform(
                        g.transform,
                        g.center,
                        start_grad_point,
                        cur_grad_point,
                        shift,
                    );
                } else {
                    let dx = cur_grad_point.x - g.center.x;
                    let dy = cur_grad_point.y - g.center.y;
                    let dist = dx.hypot(dy);
                    let l1_factor = start_radius_angle.cos().abs() + start_radius_angle.sin().abs();
                    g.radius = (dist * l1_factor).max(0.01);
                    if dist > 1e-4 {
                        let mut angle_rad = dy.atan2(dx) - start_radius_angle;
                        if shift {
                            angle_rad = (angle_rad / SNAP_STEP_RAD).round() * SNAP_STEP_RAD;
                        }
                        g.angle = angle_rad.to_degrees().rem_euclid(360.0);
                    }
                }
            }
            GradientHandleKind::Stop(_) => {
                if let Some(orig_idx) = baseline_stop_index {
                    let corner0 = radial_handle_point(g.center, g.radius, g.angle.to_radians());
                    let (_, t) = dist_to_segment(cur_grad_point, g.center, corner0);
                    let (stops, new_idx) = update_stop_offset_from_baseline(&g.stops, orig_idx, t);
                    g.stops = stops;
                    next_selected = Some(new_idx);
                }
            }
            _ => {}
        },
        Paint::Freeform(g) => {
            if let GradientHandleKind::FreeformPoint(idx) = handle
                && let Some(pt) = g.points.get_mut(idx)
            {
                if shift {
                    if delta.x.abs() >= delta.y.abs() {
                        pt.pos.x += delta.x;
                    } else {
                        pt.pos.y += delta.y;
                    }
                } else {
                    pt.pos = Vec2::new(pt.pos.x + delta.x, pt.pos.y + delta.y);
                }
                next_selected = Some(idx);
            }
        }
        Paint::Solid(_) => {}
    }

    (next, next_selected, next_angle)
}

fn radial_handle_point(center: Vec2, radius: f32, angle: f32) -> Vec2 {
    Vec2::new(
        center.x + angle.cos() * radius.max(0.0),
        center.y + angle.sin() * radius.max(0.0),
    )
}

struct GradientStopDraw {
    pos: Vec2,
    color: Hsla,
    selected: bool,
    endpoint: bool,
}

struct GradientOverlayDraw {
    handle_color: Hsla,
    handle_border: Hsla,
    axis: Option<(Vec2, Vec2)>,
    ring: Vec<Vec2>,
    focal: Option<Vec2>,
    radius_handle: Option<Vec2>,
    stops: Vec<GradientStopDraw>,
}

fn stroke_segment(
    origin: Point<Pixels>,
    a: Vec2,
    b: Vec2,
    width: f32,
    color: Hsla,
    window: &mut Window,
) {
    let mut pb = PathBuilder::stroke(px(width));
    pb.move_to(point(origin.x + px(a.x), origin.y + px(a.y)));
    pb.line_to(point(origin.x + px(b.x), origin.y + px(b.y)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn paint_circle_handle(
    origin: Point<Pixels>,
    center: Vec2,
    radius: f32,
    fill: Hsla,
    border: Hsla,
    border_width: f32,
    window: &mut Window,
) {
    let d = radius * 2.0;
    window.paint_quad(quad(
        Bounds::new(
            point(origin.x + px(center.x - radius), origin.y + px(center.y - radius)),
            size(px(d), px(d)),
        ),
        px(radius),
        fill,
        px(border_width),
        border,
        gpui::BorderStyle::Solid,
    ));
}

fn paint_diamond_handle(
    origin: Point<Pixels>,
    center: Vec2,
    radius: f32,
    fill: Hsla,
    border: Hsla,
    window: &mut Window,
) {
    let mut pb = PathBuilder::fill();
    pb.move_to(point(origin.x + px(center.x), origin.y + px(center.y - radius)));
    pb.line_to(point(origin.x + px(center.x + radius), origin.y + px(center.y)));
    pb.line_to(point(origin.x + px(center.x), origin.y + px(center.y + radius)));
    pb.line_to(point(origin.x + px(center.x - radius), origin.y + px(center.y)));
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, fill);
    }
    let mut stroke = PathBuilder::stroke(px(1.5));
    stroke.move_to(point(origin.x + px(center.x), origin.y + px(center.y - radius)));
    stroke.line_to(point(origin.x + px(center.x + radius), origin.y + px(center.y)));
    stroke.line_to(point(origin.x + px(center.x), origin.y + px(center.y + radius)));
    stroke.line_to(point(origin.x + px(center.x - radius), origin.y + px(center.y)));
    stroke.close();
    if let Ok(path) = stroke.build() {
        window.paint_path(path, border);
    }
}

fn paint_gradient_overlay(bounds: Bounds<Pixels>, draw: &GradientOverlayDraw, window: &mut Window) {
    let origin = bounds.origin;
    let halo = draw.handle_border;
    let accent = draw.handle_color;

    // Dashed radial guide ring (every other segment for a crisp dashed look).
    if draw.ring.len() >= 2 {
        for i in (0..draw.ring.len()).step_by(2) {
            let a = draw.ring[i];
            let b = draw.ring[(i + 1) % draw.ring.len()];
            stroke_segment(origin, a, b, 2.5, halo, window);
            stroke_segment(origin, a, b, 1.0, accent, window);
        }
    }

    // Main axis line with border halo.
    if let Some((a, b)) = draw.axis {
        stroke_segment(origin, a, b, 3.0, halo, window);
        stroke_segment(origin, a, b, 1.5, accent, window);
    }

    // Stop dots (interior first, endpoints on top).
    for stop in draw.stops.iter().filter(|s| !s.endpoint) {
        let r = if stop.selected { 6.5 } else { 5.0 };
        let border = if stop.selected { accent } else { halo };
        let bw = if stop.selected { 2.0 } else { 1.5 };
        paint_circle_handle(origin, stop.pos, r, stop.color, border, bw, window);
    }
    for stop in draw.stops.iter().filter(|s| s.endpoint) {
        if stop.selected {
            let transparent = Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.0,
                a: 0.0,
            };
            paint_circle_handle(origin, stop.pos, 10.0, transparent, halo, 1.5, window);
            paint_circle_handle(origin, stop.pos, 8.5, stop.color, accent, 2.5, window);
        } else {
            paint_circle_handle(origin, stop.pos, 7.0, stop.color, halo, 2.0, window);
        }
    }

    // Radial perimeter handle.
    if let Some(rh) = draw.radius_handle {
        paint_circle_handle(origin, rh, 6.0, halo, accent, 2.0, window);
    }

    // Radial focal diamond when offset from center.
    if let Some(fp) = draw.focal {
        paint_diamond_handle(origin, fp, 5.5, accent, halo, window);
    }
}

fn resolve_gradient_target_for_picker(
    picker: Option<TextChrome>,
    fill_is_grad: bool,
    stroke_is_grad: bool,
) -> Option<GradientTarget> {
    match picker {
        Some(TextChrome::PathFill) => fill_is_grad.then_some(GradientTarget::Fill),
        Some(TextChrome::PathStroke) => stroke_is_grad.then_some(GradientTarget::Stroke),
        _ => None,
    }
}

fn is_gradient_edit_tool(tool: ToolKind, node_mode: super::nodes::NodeToolMode) -> bool {
    match tool {
        ToolKind::Select => true,
        ToolKind::Node => node_mode == super::nodes::NodeToolMode::Idle,
        _ => false,
    }
}

impl Editor {
    pub(super) fn try_gradient_or_picker_select_down(
        &mut self,
        screen: Vec2,
        alt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let gradient_mode = self.active_gradient_target().is_some();
        if self.try_gradient_select_down(screen, alt, window, cx) {
            return true;
        }
        let picker_dismissed = self.gradient_edit.consume_recent_picker_close();
        if (gradient_mode || self.picker.is_some() || picker_dismissed)
            && !self.gradient_edit.is_dragging()
        {
            // Clicking canvas while a ColorPicker is open (or just dismissed by
            // outside-click in the same pointer event) only dismisses the picker
            // without clearing the current single or multi-selection.
            self.picker = None;
            self.gradient_edit.selected_stop = None;
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn active_gradient_target(&self) -> Option<(ObjectId, GradientTarget)> {
        if !matches!(
            self.picker,
            Some(TextChrome::PathFill | TextChrome::PathStroke)
        ) {
            return None;
        }
        if let Some(drag) = &self.gradient_edit.drag {
            return Some((drag.id, drag.target));
        }
        if self.session.context().mode() != EditorMode::Object
            || !is_gradient_edit_tool(self.session.context().tool(), self.nodes.tool_mode)
            || self.drag.is_some()
            || self.crop.is_open()
            || self.inline_edit.target.is_some()
            || self.menu.is_some()
            || self.session.selection().len() != 1
        {
            return None;
        }
        let id = self.session.selection().active()?;
        let Payload::Path(path) = self.session.document().object_payload_ref(id)? else {
            return None;
        };
        let fill_is_grad = path.fill.as_ref().is_some_and(is_gradient);
        let stroke_is_grad = is_gradient(&path.stroke);
        let target = resolve_gradient_target_for_picker(self.picker, fill_is_grad, stroke_is_grad)?;
        Some((id, target))
    }

    pub(super) fn try_gradient_select_down(
        &mut self,
        screen: Vec2,
        alt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((id, target)) = self.active_gradient_target() else {
            return false;
        };
        let Some(object) = self.session.document().object(id) else {
            return false;
        };
        let Some(Payload::Path(path)) = self.session.document().object_payload(id) else {
            return false;
        };
        let transform = object.transform();
        let size = path.size();
        let viewport = self.session.context().viewport();
        let Some(paint) = path_paint(&path, target) else {
            return false;
        };

        let near = |at: Vec2| (at.x - screen.x).hypot(at.y - screen.y) <= HANDLE_HIT_PX;
        let radius_angle = self.gradient_edit.radius_angle;
        struct GradientHit {
            handle: GradientHandleKind,
            stop_idx: Option<usize>,
            grad_tf: Option<[f32; 6]>,
            inserted_path: Option<VectorPath>,
            radius_angle: Option<f32>,
        }
        let mut hit: Option<GradientHit> = None;

        let make_hit = |handle, stop_idx, grad_tf, inserted_path, radius_angle| GradientHit {
            handle,
            stop_idx,
            grad_tf,
            inserted_path,
            radius_angle,
        };

        match paint {
            Paint::Linear(g) => {
                let s_scr = grad_to_screen(viewport, transform, size, g.transform, g.start);
                let e_scr = grad_to_screen(viewport, transform, size, g.transform, g.end);
                if near(s_scr) {
                    hit = Some(make_hit(GradientHandleKind::LinearStart, None, g.transform, None, None));
                } else if near(e_scr) {
                    hit = Some(make_hit(GradientHandleKind::LinearEnd, None, g.transform, None, None));
                } else {
                    for (i, stop) in g.stops.iter().enumerate() {
                        if stop.offset <= 0.01 || stop.offset >= 0.99 {
                            continue;
                        }
                        let pt = Vec2::new(
                            g.start.x + (g.end.x - g.start.x) * stop.offset,
                            g.start.y + (g.end.y - g.start.y) * stop.offset,
                        );
                        let p_scr = grad_to_screen(viewport, transform, size, g.transform, pt);
                        if near(p_scr) {
                            hit = Some(make_hit(
                                GradientHandleKind::Stop(i),
                                Some(i),
                                g.transform,
                                None,
                                None,
                            ));
                            break;
                        }
                    }
                    if hit.is_none() {
                        let (dist, t) = dist_to_segment(screen, s_scr, e_scr);
                        if dist <= AXIS_HIT_PX && (0.02..=0.98).contains(&t) {
                            let mut next_path = path.clone();
                            let color = g.sample(t);
                            if let Some(Paint::Linear(ng)) = path_paint_mut(&mut next_path, target)
                                && let Some(new_idx) =
                                    insert_stop_sorted(&mut ng.stops, GradientStop::new(t, color))
                            {
                                hit = Some(make_hit(
                                    GradientHandleKind::Stop(new_idx),
                                    Some(new_idx),
                                    g.transform,
                                    Some(next_path),
                                    None,
                                ));
                            }
                        }
                    }
                }
            }
            Paint::Radial(g) => {
                let c_scr = grad_to_screen(viewport, transform, size, g.transform, g.center);
                let r_pt = radial_handle_point(g.center, g.radius, radius_angle);
                let r_scr = grad_to_screen(viewport, transform, size, g.transform, r_pt);
                let focal_offset = (g.focal.x - g.center.x).hypot(g.focal.y - g.center.y) > 1e-3;
                if focal_offset {
                    let f_scr = grad_to_screen(viewport, transform, size, g.transform, g.focal);
                    if near(f_scr) {
                        hit = Some(make_hit(GradientHandleKind::RadialFocal, None, g.transform, None, None));
                    }
                }
                if hit.is_none() && near(c_scr) {
                    let kind = if alt {
                        GradientHandleKind::RadialFocal
                    } else {
                        GradientHandleKind::RadialCenter
                    };
                    hit = Some(make_hit(kind, None, g.transform, None, None));
                }
                if hit.is_none() && near(r_scr) {
                    hit = Some(make_hit(
                        GradientHandleKind::RadialRadius,
                        None,
                        g.transform,
                        None,
                        None,
                    ));
                }
                if hit.is_none() {
                    for (i, stop) in g.stops.iter().enumerate() {
                        if stop.offset <= 0.01 || stop.offset >= 0.99 {
                            continue;
                        }
                        let pt = radial_handle_point(g.center, g.radius * stop.offset, radius_angle);
                        let p_scr = grad_to_screen(viewport, transform, size, g.transform, pt);
                        if near(p_scr) {
                            hit = Some(make_hit(
                                GradientHandleKind::Stop(i),
                                Some(i),
                                g.transform,
                                None,
                                None,
                            ));
                            break;
                        }
                    }
                }
                if hit.is_none() {
                    let (dist, t) = dist_to_segment(screen, c_scr, r_scr);
                    if dist <= AXIS_HIT_PX && (0.02..=0.98).contains(&t) {
                        let mut next_path = path.clone();
                        let color = g.sample(t);
                        if let Some(Paint::Radial(ng)) = path_paint_mut(&mut next_path, target)
                            && let Some(new_idx) =
                                insert_stop_sorted(&mut ng.stops, GradientStop::new(t, color))
                        {
                            hit = Some(make_hit(
                                GradientHandleKind::Stop(new_idx),
                                Some(new_idx),
                                g.transform,
                                Some(next_path),
                                None,
                            ));
                        }
                    } else if radial_ring_hit(
                        screen,
                        viewport,
                        transform,
                        size,
                        g.transform,
                        g.center,
                        g.radius,
                        AXIS_HIT_PX,
                    ) {
                        hit = Some(make_hit(
                            GradientHandleKind::RadialRadius,
                            None,
                            g.transform,
                            None,
                            None,
                        ));
                    }
                }
            }
            Paint::Conic(g) => {
                let a_rad = g.angle.to_radians();
                let c_scr = grad_to_screen(viewport, transform, size, g.transform, g.center);
                let a_pt = radial_handle_point(g.center, CONIC_RING_RADIUS, a_rad);
                let a_scr = grad_to_screen(viewport, transform, size, g.transform, a_pt);
                if near(c_scr) {
                    hit = Some(make_hit(GradientHandleKind::ConicCenter, None, g.transform, None, None));
                } else if near(a_scr) {
                    hit = Some(make_hit(GradientHandleKind::ConicAngle, None, g.transform, None, None));
                } else {
                    for (i, stop) in g.stops.iter().enumerate() {
                        if stop.offset <= 0.01 || stop.offset >= 0.99 {
                            continue;
                        }
                        let pt = radial_handle_point(
                            g.center,
                            CONIC_RING_RADIUS,
                            a_rad + stop.offset * TAU,
                        );
                        let p_scr = grad_to_screen(viewport, transform, size, g.transform, pt);
                        if near(p_scr) {
                            hit = Some(make_hit(
                                GradientHandleKind::Stop(i),
                                Some(i),
                                g.transform,
                                None,
                                None,
                            ));
                            break;
                        }
                    }
                    if hit.is_none()
                        && radial_ring_hit(
                            screen,
                            viewport,
                            transform,
                            size,
                            g.transform,
                            g.center,
                            CONIC_RING_RADIUS,
                            AXIS_HIT_PX,
                        )
                    {
                        if alt {
                            hit = Some(make_hit(
                                GradientHandleKind::ConicAngle,
                                None,
                                g.transform,
                                None,
                                None,
                            ));
                        } else if let Some(gp) =
                            screen_to_grad(viewport, transform, size, g.transform, screen)
                        {
                            let t = conic_offset_at(g.center, g.angle, gp);
                            if (0.02..=0.98).contains(&t) {
                                let mut next_path = path.clone();
                                let color = g.sample(t);
                                if let Some(Paint::Conic(ng)) =
                                    path_paint_mut(&mut next_path, target)
                                    && let Some(new_idx) = insert_stop_sorted(
                                        &mut ng.stops,
                                        GradientStop::new(t, color),
                                    )
                                {
                                    hit = Some(make_hit(
                                        GradientHandleKind::Stop(new_idx),
                                        Some(new_idx),
                                        g.transform,
                                        Some(next_path),
                                        None,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            Paint::Diamond(g) => {
                let a_rad = g.angle.to_radians();
                let corners = diamond_corners(g.center, g.radius, a_rad);
                let c_scr = grad_to_screen(viewport, transform, size, g.transform, g.center);
                let corner_scr = corners.map(|c| {
                    grad_to_screen(viewport, transform, size, g.transform, c)
                });
                if near(c_scr) {
                    hit = Some(make_hit(
                        GradientHandleKind::DiamondCenter,
                        None,
                        g.transform,
                        None,
                        None,
                    ));
                } else {
                    for (k, cs) in corner_scr.iter().enumerate() {
                        if near(*cs) {
                            hit = Some(make_hit(
                                GradientHandleKind::DiamondRadius,
                                None,
                                g.transform,
                                None,
                                Some((k as f32) * FRAC_PI_2),
                            ));
                            break;
                        }
                    }
                }
                if hit.is_none() {
                    for (i, stop) in g.stops.iter().enumerate() {
                        if stop.offset <= 0.01 || stop.offset >= 0.99 {
                            continue;
                        }
                        let pt = radial_handle_point(g.center, g.radius * stop.offset, a_rad);
                        let p_scr = grad_to_screen(viewport, transform, size, g.transform, pt);
                        if near(p_scr) {
                            hit = Some(make_hit(
                                GradientHandleKind::Stop(i),
                                Some(i),
                                g.transform,
                                None,
                                None,
                            ));
                            break;
                        }
                    }
                }
                if hit.is_none() {
                    let (dist, t) = dist_to_segment(screen, c_scr, corner_scr[0]);
                    if dist <= AXIS_HIT_PX && (0.02..=0.98).contains(&t) {
                        let mut next_path = path.clone();
                        let color = g.sample(t);
                        if let Some(Paint::Diamond(ng)) = path_paint_mut(&mut next_path, target)
                            && let Some(new_idx) =
                                insert_stop_sorted(&mut ng.stops, GradientStop::new(t, color))
                        {
                            hit = Some(make_hit(
                                GradientHandleKind::Stop(new_idx),
                                Some(new_idx),
                                g.transform,
                                Some(next_path),
                                None,
                            ));
                        }
                    } else if (0..4).any(|k| {
                        dist_to_segment(screen, corner_scr[k], corner_scr[(k + 1) % 4]).0
                            <= AXIS_HIT_PX
                    }) && let Some(gp) =
                        screen_to_grad(viewport, transform, size, g.transform, screen)
                    {
                        let rel = (gp.y - g.center.y).atan2(gp.x - g.center.x) - a_rad;
                        hit = Some(make_hit(
                            GradientHandleKind::DiamondRadius,
                            None,
                            g.transform,
                            None,
                            Some(rel),
                        ));
                    }
                }
            }
            Paint::Freeform(g) => {
                for (i, pt) in g.points.iter().enumerate().rev() {
                    let p_scr = grad_to_screen(viewport, transform, size, g.transform, pt.pos);
                    if near(p_scr) {
                        hit = Some(make_hit(
                            GradientHandleKind::FreeformPoint(i),
                            Some(i),
                            g.transform,
                            None,
                            None,
                        ));
                        break;
                    }
                }
                if hit.is_none()
                    && let Some(gp) = screen_to_grad(viewport, transform, size, g.transform, screen)
                    && (0.0..=1.0).contains(&gp.x)
                    && (0.0..=1.0).contains(&gp.y)
                {
                    if g.points.len() < MAX_FREEFORM_POINTS {
                        let mut next_path = path.clone();
                        let color = g.eval_at(gp);
                        if let Some(Paint::Freeform(ng)) = path_paint_mut(&mut next_path, target) {
                            ng.points.push(FreeformPoint::new(gp, color));
                            let new_idx = ng.points.len() - 1;
                            hit = Some(make_hit(
                                GradientHandleKind::FreeformPoint(new_idx),
                                Some(new_idx),
                                g.transform,
                                Some(next_path),
                                None,
                            ));
                        }
                    } else {
                        return true;
                    }
                }
            }
            Paint::Solid(_) => {}
        }

        let Some(GradientHit {
            handle,
            stop_idx,
            grad_tf,
            inserted_path,
            radius_angle: hit_radius_angle,
        }) = hit
        else {
            return false;
        };
        let Some(start_grad_point) = screen_to_grad(viewport, transform, size, grad_tf, screen)
        else {
            return false;
        };
        self.gradient_edit.set_target(target);
        self.gradient_edit.selected_stop = stop_idx.map(|idx| (id, target, idx));

        let start_path = if let Some(next_path) = inserted_path {
            self.session.invoke_payload_edit(id, CommittedEdit::Path);
            let _ = self
                .session
                .modal_update_payload(Payload::Path(next_path.clone()));
            next_path
        } else {
            self.session.invoke_payload_edit(id, CommittedEdit::Path);
            path
        };

        self.gradient_edit.drag = Some(GradientDrag {
            id,
            target,
            handle,
            start_path,
            start_grad_point,
            start_radius_angle: hit_radius_angle.unwrap_or(radius_angle),
            baseline_stop_index: stop_idx,
        });
        self.ensure_drag_poll(window, cx);
        cx.notify();
        true
    }

    pub(super) fn gradient_drag_move(
        &mut self,
        screen: Vec2,
        world: Vec2,
        keys: GestureKeys,
    ) -> bool {
        let Some(drag) = self.gradient_edit.drag.clone() else {
            return false;
        };
        let Some(object) = self.session.document().object(drag.id) else {
            return true;
        };
        let transform = object.transform();
        let size = drag.start_path.size();
        let viewport = self.session.context().viewport();
        let grad_tf = match path_paint(&drag.start_path, drag.target) {
            Some(Paint::Linear(g)) => g.transform,
            Some(Paint::Radial(g)) => g.transform,
            Some(Paint::Conic(g)) => g.transform,
            Some(Paint::Diamond(g)) => g.transform,
            Some(Paint::Freeform(g)) => g.transform,
            _ => None,
        };
        let Some(cur_grad) = world_to_grad(transform, size, grad_tf, world) else {
            return true;
        };

        let snapped_grad = if keys.shift {
            match (drag.handle, path_paint(&drag.start_path, drag.target)) {
                (GradientHandleKind::LinearStart, Some(Paint::Linear(g))) => {
                    let anchor_scr = grad_to_screen(viewport, transform, size, grad_tf, g.end);
                    let snapped_scr = snap_screen_angle_15(anchor_scr, screen);
                    screen_to_grad(viewport, transform, size, grad_tf, snapped_scr)
                }
                (GradientHandleKind::LinearEnd, Some(Paint::Linear(g))) => {
                    let anchor_scr = grad_to_screen(viewport, transform, size, grad_tf, g.start);
                    let snapped_scr = snap_screen_angle_15(anchor_scr, screen);
                    screen_to_grad(viewport, transform, size, grad_tf, snapped_scr)
                }
                _ => None,
            }
        } else {
            None
        };

        let (next_path, next_stop_idx, next_angle) = apply_gradient_drag(
            &drag.start_path,
            drag.target,
            drag.handle,
            drag.baseline_stop_index,
            drag.start_grad_point,
            cur_grad,
            snapped_grad,
            drag.start_radius_angle,
            keys.shift,
            keys.alt,
        );
        self.gradient_edit.radius_angle = next_angle;
        if let Some(idx) = next_stop_idx {
            self.gradient_edit.selected_stop = Some((drag.id, drag.target, idx));
        }
        let _ = self.session.modal_update_payload(Payload::Path(next_path));
        true
    }

    pub(super) fn gradient_drag_up(&mut self, cx: &mut Context<Self>) -> bool {
        if self.gradient_edit.drag.take().is_some() {
            let _ = self.session.modal_confirm();
            cx.notify();
            return true;
        }
        false
    }

    pub(crate) fn cancel_gradient_gesture(&mut self) -> bool {
        if self.gradient_edit.drag.take().is_some() {
            let _ = self.session.modal_cancel();
            return true;
        }
        false
    }

    pub(super) fn delete_selected_gradient_stop(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((sel_id, sel_target, stop_idx)) = self.gradient_edit.selected_stop else {
            return false;
        };
        if self.active_gradient_target() != Some((sel_id, sel_target)) {
            return false;
        }
        let Some(Payload::Path(mut path)) = self.session.document().object_payload(sel_id) else {
            return false;
        };
        if !remove_gradient_stop(&mut path, sel_target, stop_idx) {
            return false;
        }
        self.gradient_edit.selected_stop = match path_paint(&path, sel_target) {
            Some(Paint::Freeform(g)) if !g.points.is_empty() => {
                Some((sel_id, sel_target, stop_idx.min(g.points.len() - 1)))
            }
            _ => None,
        };
        let _ = self.session.exec(SetPath {
            id: sel_id,
            path,
            coalesce: false,
        });
        cx.notify();
        true
    }

    pub(super) fn gradient_handles_stage_layer(&self, theme: &Theme) -> Option<AnyElement> {
        let (id, target) = self.active_gradient_target()?;
        let object = self.session.document().object(id)?;
        let Payload::Path(path) = self.session.document().object_payload_ref(id)? else {
            return None;
        };
        let paint = path_paint(path, target)?;
        let transform = object.transform();
        let size = path.size();
        let viewport = self.session.context().viewport();
        let selected_idx = self
            .gradient_edit
            .selected_stop
            .filter(|(sid, st, _)| *sid == id && *st == target)
            .map(|(_, _, idx)| idx);

        let draw = match paint {
            Paint::Linear(g) => {
                let s_scr = grad_to_screen(viewport, transform, size, g.transform, g.start);
                let e_scr = grad_to_screen(viewport, transform, size, g.transform, g.end);
                let stops = g
                    .stops
                    .iter()
                    .enumerate()
                    .map(|(i, stop)| {
                        let pt = Vec2::new(
                            g.start.x + (g.end.x - g.start.x) * stop.offset,
                            g.start.y + (g.end.y - g.start.y) * stop.offset,
                        );
                        GradientStopDraw {
                            pos: grad_to_screen(viewport, transform, size, g.transform, pt),
                            color: to_hsla(ui_color(stop.color)),
                            selected: selected_idx == Some(i),
                            endpoint: stop.offset <= 0.01 || stop.offset >= 0.99,
                        }
                    })
                    .collect();
                GradientOverlayDraw {
                    handle_color: to_hsla(theme.handle.handle_color),
                    handle_border: to_hsla(theme.handle.handle_border),
                    axis: Some((s_scr, e_scr)),
                    ring: Vec::new(),
                    focal: None,
                    radius_handle: None,
                    stops,
                }
            }
            Paint::Radial(g) => {
                let angle = self.gradient_edit.radius_angle;
                let c_scr = grad_to_screen(viewport, transform, size, g.transform, g.center);
                let r_pt = radial_handle_point(g.center, g.radius, angle);
                let r_scr = grad_to_screen(viewport, transform, size, g.transform, r_pt);
                let ring = (0..RADIAL_RING_SAMPLES)
                    .map(|i| {
                        let a = (i as f32 / RADIAL_RING_SAMPLES as f32) * 2.0 * PI;
                        let pt = radial_handle_point(g.center, g.radius, a);
                        grad_to_screen(viewport, transform, size, g.transform, pt)
                    })
                    .collect();
                let focal_offset = (g.focal.x - g.center.x).hypot(g.focal.y - g.center.y) > 1e-3;
                let focal = focal_offset
                    .then(|| grad_to_screen(viewport, transform, size, g.transform, g.focal));
                let stops = g
                    .stops
                    .iter()
                    .enumerate()
                    .map(|(i, stop)| {
                        let pt = radial_handle_point(g.center, g.radius * stop.offset, angle);
                        GradientStopDraw {
                            pos: grad_to_screen(viewport, transform, size, g.transform, pt),
                            color: to_hsla(ui_color(stop.color)),
                            selected: selected_idx == Some(i),
                            endpoint: stop.offset <= 0.01,
                        }
                    })
                    .collect();
                GradientOverlayDraw {
                    handle_color: to_hsla(theme.handle.handle_color),
                    handle_border: to_hsla(theme.handle.handle_border),
                    axis: Some((c_scr, r_scr)),
                    ring,
                    focal,
                    radius_handle: Some(r_scr),
                    stops,
                }
            }
            Paint::Conic(g) => {
                let a_rad = g.angle.to_radians();
                let c_scr = grad_to_screen(viewport, transform, size, g.transform, g.center);
                let a_pt = radial_handle_point(g.center, CONIC_RING_RADIUS, a_rad);
                let a_scr = grad_to_screen(viewport, transform, size, g.transform, a_pt);
                let ring = (0..RADIAL_RING_SAMPLES)
                    .map(|i| {
                        let a = (i as f32 / RADIAL_RING_SAMPLES as f32) * TAU;
                        let pt = radial_handle_point(g.center, CONIC_RING_RADIUS, a);
                        grad_to_screen(viewport, transform, size, g.transform, pt)
                    })
                    .collect();
                let mut stops = Vec::with_capacity(g.stops.len().max(1));
                stops.push(GradientStopDraw {
                    pos: c_scr,
                    color: to_hsla(ui_color(g.representative_rgba())),
                    selected: selected_idx == Some(0),
                    endpoint: true,
                });
                for (i, stop) in g.stops.iter().enumerate() {
                    if stop.offset <= 0.01 || stop.offset >= 0.99 {
                        continue;
                    }
                    let pt = radial_handle_point(
                        g.center,
                        CONIC_RING_RADIUS,
                        a_rad + stop.offset * TAU,
                    );
                    stops.push(GradientStopDraw {
                        pos: grad_to_screen(viewport, transform, size, g.transform, pt),
                        color: to_hsla(ui_color(stop.color)),
                        selected: selected_idx == Some(i),
                        endpoint: false,
                    });
                }
                GradientOverlayDraw {
                    handle_color: to_hsla(theme.handle.handle_color),
                    handle_border: to_hsla(theme.handle.handle_border),
                    axis: Some((c_scr, a_scr)),
                    ring,
                    focal: None,
                    radius_handle: Some(a_scr),
                    stops,
                }
            }
            Paint::Diamond(g) => {
                let a_rad = g.angle.to_radians();
                let c_scr = grad_to_screen(viewport, transform, size, g.transform, g.center);
                let corners = diamond_corners(g.center, g.radius, a_rad);
                let r_scr = grad_to_screen(viewport, transform, size, g.transform, corners[0]);
                let ring = diamond_ring_points(g.center, g.radius, a_rad)
                    .into_iter()
                    .map(|pt| grad_to_screen(viewport, transform, size, g.transform, pt))
                    .collect();
                let stops = g
                    .stops
                    .iter()
                    .enumerate()
                    .map(|(i, stop)| {
                        let pt = radial_handle_point(g.center, g.radius * stop.offset, a_rad);
                        GradientStopDraw {
                            pos: grad_to_screen(viewport, transform, size, g.transform, pt),
                            color: to_hsla(ui_color(stop.color)),
                            selected: selected_idx == Some(i),
                            endpoint: stop.offset <= 0.01,
                        }
                    })
                    .collect();
                GradientOverlayDraw {
                    handle_color: to_hsla(theme.handle.handle_color),
                    handle_border: to_hsla(theme.handle.handle_border),
                    axis: Some((c_scr, r_scr)),
                    ring,
                    focal: None,
                    radius_handle: Some(r_scr),
                    stops,
                }
            }
            Paint::Freeform(g) => {
                let stops = g
                    .points
                    .iter()
                    .enumerate()
                    .map(|(i, pt)| GradientStopDraw {
                        pos: grad_to_screen(viewport, transform, size, g.transform, pt.pos),
                        color: to_hsla(ui_color(pt.color)),
                        selected: selected_idx == Some(i),
                        endpoint: true,
                    })
                    .collect();
                GradientOverlayDraw {
                    handle_color: to_hsla(theme.handle.handle_color),
                    handle_border: to_hsla(theme.handle.handle_border),
                    axis: None,
                    ring: Vec::new(),
                    focal: None,
                    radius_handle: None,
                    stops,
                }
            }
            Paint::Solid(_) => return None,
        };

        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, _| paint_gradient_overlay(bounds, &draw, window),
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{
        AddObject, ConicGradient, DiamondGradient, FreeformGradient, LinearGradient, NewObject,
        RadialGradient, Rgba, Session,
    };

    fn red() -> Rgba {
        Rgba::new(1.0, 0.0, 0.0, 1.0)
    }

    fn green() -> Rgba {
        Rgba::new(0.0, 1.0, 0.0, 1.0)
    }

    fn blue() -> Rgba {
        Rgba::new(0.0, 0.0, 1.0, 1.0)
    }

    #[test]
    fn grad_world_round_trip_handles_rotation_scale_and_affine_transform() {
        let tf = Transform2D {
            translation: Vec2::new(120.0, -45.0),
            rotation: 0.65,
            scale: Vec2::new(1.8, 0.75),
        };
        let size = Vec2::new(200.0, 120.0);
        let grad_tf = Some([1.2, 0.3, -0.25, 0.8, 0.1, -0.05]);
        let pt = Vec2::new(0.25, 0.7);
        let world = grad_to_world(tf, size, grad_tf, pt);
        let back = world_to_grad(tf, size, grad_tf, world).expect("invertible");
        assert!((back.x - pt.x).abs() < 1e-4, "x mismatch: {back:?} vs {pt:?}");
        assert!((back.y - pt.y).abs() < 1e-4, "y mismatch: {back:?} vs {pt:?}");
    }

    #[test]
    fn shift_snap_linear_endpoint_snaps_to_15_degree_increments() {
        let anchor = Vec2::new(100.0, 100.0);
        let raw_angle = 19.0_f32.to_radians();
        let cursor = Vec2::new(anchor.x + raw_angle.cos() * 80.0, anchor.y + raw_angle.sin() * 80.0);
        let snapped = snap_screen_angle_15(anchor, cursor);
        let out_angle = (snapped.y - anchor.y)
            .atan2(snapped.x - anchor.x)
            .to_degrees();
        assert!((out_angle - 15.0).abs() < 1e-3, "got {out_angle} deg");
        let dist = (snapped.x - anchor.x).hypot(snapped.y - anchor.y);
        assert!((dist - 80.0).abs() < 1e-3, "dist {dist}");
    }

    #[test]
    fn linear_stop_insert_move_reorder_and_delete() {
        let mut path = VectorPath::rectangle(100.0, 60.0, 0.0);
        path.fill = Some(Paint::Linear(LinearGradient::new(
            Vec2::new(0.0, 0.5),
            Vec2::new(1.0, 0.5),
            vec![GradientStop::new(0.0, red()), GradientStop::new(1.0, blue())],
        )));
        let Paint::Linear(ref mut g) = *path.fill.as_mut().unwrap() else {
            panic!("expected linear");
        };
        let mid_idx = insert_stop_sorted(&mut g.stops, GradientStop::new(0.3, green())).unwrap();
        assert_eq!(mid_idx, 1);
        assert_eq!(g.stops.len(), 3);

        // Drag the green stop (baseline idx 1) all the way past the blue stop.
        let (moved, new_idx, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::Stop(mid_idx),
            Some(mid_idx),
            Vec2::new(0.3, 0.5),
            Vec2::new(0.95, 0.5),
            None,
            0.0,
            false,
            false,
        );
        let Some(Paint::Linear(ref mg)) = moved.fill else {
            panic!("expected linear");
        };
        assert_eq!(new_idx, Some(1));
        assert_eq!(mg.stops[1].color, green());
        assert!((mg.stops[1].offset - 0.95).abs() < 1e-4);

        // Delete removes green; deleting again refuses to drop below 2 stops.
        let mut after_del = moved;
        assert!(remove_gradient_stop(&mut after_del, GradientTarget::Fill, 1));
        assert!(!remove_gradient_stop(&mut after_del, GradientTarget::Fill, 0));
        let Some(Paint::Linear(ref dg)) = after_del.fill else {
            panic!("expected linear");
        };
        assert_eq!(dg.stops.len(), 2);
    }

    #[test]
    fn radial_center_moves_focal_together_and_focal_clamps_inside_radius() {
        let mut path = VectorPath::rectangle(100.0, 100.0, 0.0);
        let mut rg = RadialGradient::new(
            Vec2::new(0.5, 0.5),
            0.4,
            vec![GradientStop::new(0.0, red()), GradientStop::new(1.0, blue())],
        );
        rg.focal = Vec2::new(0.6, 0.5);
        path.fill = Some(Paint::Radial(rg));

        let (moved_center, _, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::RadialCenter,
            None,
            Vec2::new(0.5, 0.5),
            Vec2::new(0.6, 0.7),
            None,
            0.0,
            false,
            false,
        );
        let Some(Paint::Radial(ref mcg)) = moved_center.fill else {
            panic!("expected radial");
        };
        assert!((mcg.center.x - 0.6).abs() < 1e-4);
        assert!((mcg.center.y - 0.7).abs() < 1e-4);
        assert!((mcg.focal.x - 0.7).abs() < 1e-4);
        assert!((mcg.focal.y - 0.7).abs() < 1e-4);

        let (moved_focal, _, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::RadialFocal,
            None,
            Vec2::new(0.6, 0.5),
            Vec2::new(2.0, 0.5),
            None,
            0.0,
            false,
            false,
        );
        let Some(Paint::Radial(ref mfg)) = moved_focal.fill else {
            panic!("expected radial");
        };
        let dist = (mfg.focal.x - mfg.center.x).hypot(mfg.focal.y - mfg.center.y);
        assert!(dist <= 0.4 * 0.98 + 1e-4, "focal escaped radius: {dist}");
    }

    #[test]
    fn modal_gradient_drag_confirm_cancel_undo_redo_single_step() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut start_path = VectorPath::rectangle(120.0, 80.0, 0.0);
        start_path.fill = Some(Paint::Linear(LinearGradient::new(
            Vec2::new(0.0, 0.5),
            Vec2::new(1.0, 0.5),
            vec![GradientStop::new(0.0, red()), GradientStop::new(1.0, blue())],
        )));
        let id = match session.exec(AddObject {
            name: "Grad".into(),
            object: NewObject::Path(start_path.clone()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            duckx_core::OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };
        let undo_before = session.history().len();

        // Cancel restores original paint and pushes no history.
        session.invoke_payload_edit(id, CommittedEdit::Path);
        let (cancelled_preview, _, _) = apply_gradient_drag(
            &start_path,
            GradientTarget::Fill,
            GradientHandleKind::LinearEnd,
            None,
            Vec2::new(1.0, 0.5),
            Vec2::new(0.5, 0.2),
            None,
            0.0,
            false,
            false,
        );
        let _ = session.modal_update_payload(Payload::Path(cancelled_preview));
        let _ = session.modal_cancel();
        assert_eq!(session.history().len(), undo_before);
        let Payload::Path(after_cancel) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(after_cancel.fill, start_path.fill);

        // Multi-step drag + confirm pushes exactly 1 undo step; undo/redo restore both endpoints.
        session.invoke_payload_edit(id, CommittedEdit::Path);
        let (mid, _, _) = apply_gradient_drag(
            &start_path,
            GradientTarget::Fill,
            GradientHandleKind::LinearEnd,
            None,
            Vec2::new(1.0, 0.5),
            Vec2::new(0.8, 0.2),
            None,
            0.0,
            false,
            false,
        );
        let _ = session.modal_update_payload(Payload::Path(mid));
        let (final_path, _, _) = apply_gradient_drag(
            &start_path,
            GradientTarget::Fill,
            GradientHandleKind::LinearEnd,
            None,
            Vec2::new(1.0, 0.5),
            Vec2::new(0.6, 0.9),
            None,
            0.0,
            false,
            false,
        );
        let _ = session.modal_update_payload(Payload::Path(final_path.clone()));
        let _ = session.modal_confirm();
        assert_eq!(session.history().len(), undo_before + 1);

        assert!(session.undo());
        let Payload::Path(after_undo) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(after_undo.fill, start_path.fill);

        assert!(session.redo());
        let Payload::Path(after_redo) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(after_redo.fill, final_path.fill);
    }

    #[test]
    fn alt_drag_reshapes_radial_conic_and_diamond_keeping_center_pinned_and_cursor_glued() {
        let tf = Transform2D::IDENTITY;
        let size = Vec2::new(200.0, 120.0);
        let center = Vec2::new(0.5, 0.5);
        let start_pt = Vec2::new(0.9, 0.5);
        let cur_pt = Vec2::new(0.5, 0.9); // rotate 90° and keep radius 0.4 -> stretches to vertical
        let cur_pt_scaled = Vec2::new(0.5, 1.1); // length 0.6 (1.5x stretch along target ray)

        let apply_affine = |m: [f32; 6], p: Vec2| -> Vec2 {
            Vec2::new(m[0] * p.x + m[2] * p.y + m[4], m[1] * p.x + m[3] * p.y + m[5])
        };

        let check = |name: &str, path: VectorPath, handle: GradientHandleKind| {
            let (reshaped, _, _) = apply_gradient_drag(
                &path,
                GradientTarget::Fill,
                handle,
                None,
                start_pt,
                cur_pt_scaled,
                None,
                0.0,
                false,
                true,
            );
            let new_tf = match path_paint(&reshaped, GradientTarget::Fill).unwrap() {
                Paint::Radial(g) => {
                    assert!((g.radius - 0.4).abs() < 1e-5, "{name}: radius changed");
                    g.transform.expect("radial transform")
                }
                Paint::Conic(g) => {
                    assert!(g.angle.abs() < 1e-5, "{name}: angle changed");
                    g.transform.expect("conic transform")
                }
                Paint::Diamond(g) => {
                    assert!((g.radius - 0.4).abs() < 1e-5, "{name}: radius changed");
                    assert!(g.angle.abs() < 1e-5, "{name}: angle changed");
                    g.transform.expect("diamond transform")
                }
                _ => panic!("unexpected paint"),
            };

            // 1. Center stays pinned.
            let c_world = grad_to_world(tf, size, Some(new_tf), center);
            let c_orig = grad_to_world(tf, size, None, center);
            assert!(
                (c_world.x - c_orig.x).abs() < 1e-3 && (c_world.y - c_orig.y).abs() < 1e-3,
                "{name}: center moved"
            );

            // 2. Grabbed point maps 1-to-1 to cursor.
            let mapped = apply_affine(new_tf, start_pt);
            assert!(
                (mapped.x - cur_pt_scaled.x).abs() < 1e-4
                    && (mapped.y - cur_pt_scaled.y).abs() < 1e-4,
                "{name}: cursor mismatch {mapped:?} vs {cur_pt_scaled:?}"
            );

            // 3. Perpendicular semi-axis length is preserved (true elliptical reshape).
            let perp = Vec2::new(center.x, center.y + 0.4);
            let perp_mapped = apply_affine(new_tf, perp);
            let perp_len = (perp_mapped.x - center.x).hypot(perp_mapped.y - center.y);
            assert!(
                (perp_len - 0.4).abs() < 1e-4,
                "{name}: perpendicular axis changed to {perp_len}"
            );

            // 4. Second consecutive alt-drag composes cleanly.
            let (reshaped2, _, _) = apply_gradient_drag(
                &reshaped,
                GradientTarget::Fill,
                handle,
                None,
                start_pt,
                cur_pt,
                None,
                0.0,
                false,
                true,
            );
            let tf2 = match path_paint(&reshaped2, GradientTarget::Fill).unwrap() {
                Paint::Radial(g) => g.transform.unwrap(),
                Paint::Conic(g) => g.transform.unwrap(),
                Paint::Diamond(g) => g.transform.unwrap(),
                _ => panic!("unexpected paint"),
            };
            let det2 = tf2[0] * tf2[3] - tf2[1] * tf2[2];
            assert!(det2.is_finite() && det2.abs() > 1e-4, "{name}: singular transform");

            // 5. Releasing Alt reverts cleanly to uniform drag from start_path.
            let (uniform, _, _) = apply_gradient_drag(
                &path,
                GradientTarget::Fill,
                handle,
                None,
                start_pt,
                cur_pt_scaled,
                None,
                0.0,
                false,
                false,
            );
            let uniform_tf = match path_paint(&uniform, GradientTarget::Fill).unwrap() {
                Paint::Radial(g) => g.transform,
                Paint::Conic(g) => g.transform,
                Paint::Diamond(g) => g.transform,
                _ => panic!("unexpected paint"),
            };
            assert!(uniform_tf.is_none(), "{name}: uniform drag kept transform");
        };

        let mut p_rad = VectorPath::rectangle(size.x, size.y, 0.0);
        p_rad.fill = Some(Paint::Radial(RadialGradient::new(
            center,
            0.4,
            vec![GradientStop::new(0.0, red()), GradientStop::new(1.0, blue())],
        )));
        check("radial", p_rad, GradientHandleKind::RadialRadius);

        let mut p_con = VectorPath::rectangle(size.x, size.y, 0.0);
        p_con.fill = Some(Paint::Conic(ConicGradient::new(
            center,
            0.0,
            vec![GradientStop::new(0.0, red()), GradientStop::new(1.0, blue())],
        )));
        check("conic", p_con, GradientHandleKind::ConicAngle);

        let mut p_dia = VectorPath::rectangle(size.x, size.y, 0.0);
        p_dia.fill = Some(Paint::Diamond(DiamondGradient::new(
            center,
            0.4,
            0.0,
            vec![GradientStop::new(0.0, red()), GradientStop::new(1.0, blue())],
        )));
        check("diamond", p_dia, GradientHandleKind::DiamondRadius);
    }

    #[test]
    fn gradient_handles_only_activate_when_matching_color_picker_is_open() {
        assert_eq!(resolve_gradient_target_for_picker(None, true, true), None);
        assert_eq!(
            resolve_gradient_target_for_picker(Some(TextChrome::Fill), true, true),
            None
        );
        assert_eq!(
            resolve_gradient_target_for_picker(Some(TextChrome::PathFill), false, true),
            None
        );
        assert_eq!(
            resolve_gradient_target_for_picker(Some(TextChrome::PathFill), true, false),
            Some(GradientTarget::Fill)
        );
        assert_eq!(
            resolve_gradient_target_for_picker(Some(TextChrome::PathStroke), true, false),
            None
        );
        assert_eq!(
            resolve_gradient_target_for_picker(Some(TextChrome::PathStroke), false, true),
            Some(GradientTarget::Stroke)
        );
    }

    #[test]
    fn radial_ring_perimeter_hit_detects_dashed_circle() {
        let vp = Viewport::new(Vec2::new(800.0, 600.0));
        let tf = Transform2D {
            translation: Vec2::new(50.0, 30.0),
            rotation: 0.4,
            scale: Vec2::new(1.5, 0.8),
        };
        let size = Vec2::new(200.0, 120.0);
        let center = Vec2::new(0.5, 0.5);
        let radius = 0.4;
        let on_ring = grad_to_screen(
            vp,
            tf,
            size,
            None,
            radial_handle_point(center, radius, 1.2),
        );
        assert!(radial_ring_hit(on_ring, vp, tf, size, None, center, radius, AXIS_HIT_PX));
        let far_away = Vec2::new(on_ring.x + 80.0, on_ring.y + 80.0);
        assert!(!radial_ring_hit(far_away, vp, tf, size, None, center, radius, AXIS_HIT_PX));
    }

    #[test]
    fn is_gradient_matches_all_five_gradient_variants() {
        assert!(!is_gradient(&Paint::Solid(red())));
        assert!(is_gradient(&Paint::Linear(LinearGradient::new(
            Vec2::new(0.0, 0.5),
            Vec2::new(1.0, 0.5),
            vec![GradientStop::new(0.0, red()), GradientStop::new(1.0, blue())],
        ))));
        assert!(is_gradient(&Paint::Radial(RadialGradient::centered(vec![
            GradientStop::new(0.0, red()),
            GradientStop::new(1.0, blue()),
        ]))));
        assert!(is_gradient(&Paint::Conic(ConicGradient::centered(
            0.0,
            vec![GradientStop::new(0.0, red()), GradientStop::new(1.0, blue())],
        ))));
        assert!(is_gradient(&Paint::Diamond(DiamondGradient::centered(vec![
            GradientStop::new(0.0, red()),
            GradientStop::new(1.0, blue()),
        ]))));
        assert!(is_gradient(&Paint::Freeform(
            FreeformGradient::default_four_corner()
        )));
    }

    #[test]
    fn conic_drag_center_angle_shift_snap_and_ring_stops() {
        let mut path = VectorPath::rectangle(100.0, 100.0, 0.0);
        path.fill = Some(Paint::Conic(ConicGradient::new(
            Vec2::new(0.5, 0.5),
            0.0,
            vec![
                GradientStop::new(0.0, red()),
                GradientStop::new(0.25, green()),
                GradientStop::new(1.0, blue()),
            ],
        )));

        // Translate center.
        let (moved_center, _, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::ConicCenter,
            None,
            Vec2::new(0.5, 0.5),
            Vec2::new(0.6, 0.4),
            None,
            0.0,
            false,
            false,
        );
        let Some(Paint::Conic(ref cg)) = moved_center.fill else {
            panic!("expected conic");
        };
        assert!((cg.center.x - 0.6).abs() < 1e-4);
        assert!((cg.center.y - 0.4).abs() < 1e-4);

        // Rotate angle with Shift snap (~19° -> 15°).
        let raw_rad = 19.0_f32.to_radians();
        let (rotated, _, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::ConicAngle,
            None,
            Vec2::new(0.9, 0.5),
            Vec2::new(0.5 + raw_rad.cos() * 0.4, 0.5 + raw_rad.sin() * 0.4),
            None,
            0.0,
            true,
            false,
        );
        let Some(Paint::Conic(ref rg)) = rotated.fill else {
            panic!("expected conic");
        };
        assert!((rg.angle - 15.0).abs() < 1e-3, "got {}", rg.angle);

        // Drag middle stop around ring to ~270° (offset 0.75).
        let (moved_stop, new_idx, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::Stop(1),
            Some(1),
            Vec2::new(0.5, 0.82),
            Vec2::new(0.5, 0.18),
            None,
            0.0,
            false,
            false,
        );
        let Some(Paint::Conic(ref sg)) = moved_stop.fill else {
            panic!("expected conic");
        };
        assert_eq!(new_idx, Some(1));
        assert!((sg.stops[1].offset - 0.75).abs() < 1e-3, "got {}", sg.stops[1].offset);

        // Delete down to 2 stops; refuse below 2.
        let mut after_del = moved_stop;
        assert!(remove_gradient_stop(&mut after_del, GradientTarget::Fill, 1));
        assert!(!remove_gradient_stop(&mut after_del, GradientTarget::Fill, 0));
    }

    #[test]
    fn diamond_drag_center_radius_angle_and_stops() {
        let mut path = VectorPath::rectangle(100.0, 100.0, 0.0);
        path.fill = Some(Paint::Diamond(DiamondGradient::new(
            Vec2::new(0.5, 0.5),
            0.4,
            0.0,
            vec![
                GradientStop::new(0.0, red()),
                GradientStop::new(0.5, green()),
                GradientStop::new(1.0, blue()),
            ],
        )));

        // Translate center.
        let (moved_center, _, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::DiamondCenter,
            None,
            Vec2::new(0.5, 0.5),
            Vec2::new(0.35, 0.65),
            None,
            0.0,
            false,
            false,
        );
        let Some(Paint::Diamond(ref cg)) = moved_center.fill else {
            panic!("expected diamond");
        };
        assert!((cg.center.x - 0.35).abs() < 1e-4);
        assert!((cg.center.y - 0.65).abs() < 1e-4);

        // Drag corner 1 (rel = 90°) with Shift snap (~109° -> angle 15°).
        let raw_rad = 109.0_f32.to_radians();
        let (corner1, _, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::DiamondRadius,
            None,
            Vec2::new(0.5, 0.9),
            Vec2::new(0.5 + raw_rad.cos() * 0.5, 0.5 + raw_rad.sin() * 0.5),
            None,
            FRAC_PI_2,
            true,
            false,
        );
        let Some(Paint::Diamond(ref c1g)) = corner1.fill else {
            panic!("expected diamond");
        };
        assert!((c1g.radius - 0.5).abs() < 1e-3, "got {}", c1g.radius);
        assert!((c1g.angle - 15.0).abs() < 1e-3, "got {}", c1g.angle);

        // Drag edge midpoint (rel = 45°): L1 factor is sqrt(2), so radius stays 0.4 without jump.
        let rel = 45.0_f32.to_radians();
        let dist = 0.4 / 2.0_f32.sqrt();
        let (edge_mid, _, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::DiamondRadius,
            None,
            Vec2::new(0.5 + rel.cos() * dist, 0.5 + rel.sin() * dist),
            Vec2::new(0.5 + rel.cos() * dist, 0.5 + rel.sin() * dist),
            None,
            rel,
            false,
            false,
        );
        let Some(Paint::Diamond(ref emg)) = edge_mid.fill else {
            panic!("expected diamond");
        };
        assert!((emg.radius - 0.4).abs() < 1e-3, "got {}", emg.radius);
        assert!(emg.angle.abs() < 1e-3, "got {}", emg.angle);

        // Drag stop along primary arm (center 0.5 -> corner0 0.9).
        let (moved_stop, new_idx, _) = apply_gradient_drag(
            &path,
            GradientTarget::Fill,
            GradientHandleKind::Stop(1),
            Some(1),
            Vec2::new(0.7, 0.5),
            Vec2::new(0.8, 0.5),
            None,
            0.0,
            false,
            false,
        );
        let Some(Paint::Diamond(ref sg)) = moved_stop.fill else {
            panic!("expected diamond");
        };
        assert_eq!(new_idx, Some(1));
        assert!((sg.stops[1].offset - 0.75).abs() < 1e-3, "got {}", sg.stops[1].offset);

        // Delete down to 2 stops; refuse below 2.
        let mut after_del = moved_stop;
        assert!(remove_gradient_stop(&mut after_del, GradientTarget::Fill, 1));
        assert!(!remove_gradient_stop(&mut after_del, GradientTarget::Fill, 0));
    }

    #[test]
    fn freeform_drag_point_shift_axis_lock_delete_and_modal_undo_redo() {
        let mut start_path = VectorPath::rectangle(120.0, 120.0, 0.0);
        start_path.fill = Some(Paint::Freeform(FreeformGradient::new(vec![
            FreeformPoint::new(Vec2::new(0.2, 0.2), red()),
            FreeformPoint::new(Vec2::new(0.8, 0.8), blue()),
        ])));

        // Free drag moves both axes.
        let (free_moved, sel_idx, _) = apply_gradient_drag(
            &start_path,
            GradientTarget::Fill,
            GradientHandleKind::FreeformPoint(0),
            Some(0),
            Vec2::new(0.2, 0.2),
            Vec2::new(0.35, 0.45),
            None,
            0.0,
            false,
            false,
        );
        let Some(Paint::Freeform(ref fg)) = free_moved.fill else {
            panic!("expected freeform");
        };
        assert_eq!(sel_idx, Some(0));
        assert!((fg.points[0].pos.x - 0.35).abs() < 1e-4);
        assert!((fg.points[0].pos.y - 0.45).abs() < 1e-4);

        // Shift drag locks to dominant axis (horizontal).
        let (horiz_locked, _, _) = apply_gradient_drag(
            &start_path,
            GradientTarget::Fill,
            GradientHandleKind::FreeformPoint(0),
            Some(0),
            Vec2::new(0.2, 0.2),
            Vec2::new(0.5, 0.28),
            None,
            0.0,
            true,
            false,
        );
        let Some(Paint::Freeform(ref hg)) = horiz_locked.fill else {
            panic!("expected freeform");
        };
        assert!((hg.points[0].pos.x - 0.5).abs() < 1e-4);
        assert!((hg.points[0].pos.y - 0.2).abs() < 1e-4);

        // Shift drag locks to dominant axis (vertical).
        let (vert_locked, _, _) = apply_gradient_drag(
            &start_path,
            GradientTarget::Fill,
            GradientHandleKind::FreeformPoint(0),
            Some(0),
            Vec2::new(0.2, 0.2),
            Vec2::new(0.25, 0.6),
            None,
            0.0,
            true,
            false,
        );
        let Some(Paint::Freeform(ref vg)) = vert_locked.fill else {
            panic!("expected freeform");
        };
        assert!((vg.points[0].pos.x - 0.2).abs() < 1e-4);
        assert!((vg.points[0].pos.y - 0.6).abs() < 1e-4);

        // Delete enforces MIN_FREEFORM_POINTS (2).
        let mut two_pts = start_path.clone();
        assert!(!remove_gradient_stop(&mut two_pts, GradientTarget::Fill, 0));
        let mut three_pts = start_path.clone();
        if let Some(Paint::Freeform(ref mut g)) = three_pts.fill {
            g.points.push(FreeformPoint::new(Vec2::new(0.5, 0.5), green()));
        }
        assert!(remove_gradient_stop(&mut three_pts, GradientTarget::Fill, 2));
        assert!(!remove_gradient_stop(&mut three_pts, GradientTarget::Fill, 0));

        // Modal flow: insert + drag + confirm = 1 undo step; cancel = 0 history.
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let id = match session.exec(AddObject {
            name: "Freeform".into(),
            object: NewObject::Path(start_path.clone()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            duckx_core::OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };
        let undo_before = session.history().len();

        // Cancel.
        session.invoke_payload_edit(id, CommittedEdit::Path);
        let mut inserted = start_path.clone();
        if let Some(Paint::Freeform(ref mut g)) = inserted.fill {
            g.points.push(FreeformPoint::new(Vec2::new(0.5, 0.5), green()));
        }
        let _ = session.modal_update_payload(Payload::Path(inserted.clone()));
        let _ = session.modal_cancel();
        assert_eq!(session.history().len(), undo_before);
        let Payload::Path(after_cancel) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(after_cancel.fill, start_path.fill);

        // Insert + drag + confirm -> 1 undo step.
        session.invoke_payload_edit(id, CommittedEdit::Path);
        let _ = session.modal_update_payload(Payload::Path(inserted.clone()));
        let (final_path, _, _) = apply_gradient_drag(
            &inserted,
            GradientTarget::Fill,
            GradientHandleKind::FreeformPoint(2),
            Some(2),
            Vec2::new(0.5, 0.5),
            Vec2::new(0.65, 0.3),
            None,
            0.0,
            false,
            false,
        );
        let _ = session.modal_update_payload(Payload::Path(final_path.clone()));
        let _ = session.modal_confirm();
        assert_eq!(session.history().len(), undo_before + 1);

        assert!(session.undo());
        let Payload::Path(after_undo) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(after_undo.fill, start_path.fill);

        assert!(session.redo());
        let Payload::Path(after_redo) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(after_redo.fill, final_path.fill);
    }

    #[test]
    fn recent_picker_close_consumes_once_and_expires() {
        let mut state = GradientEditState::default();
        assert!(!state.consume_recent_picker_close());
        state.note_picker_closed();
        assert!(state.consume_recent_picker_close());
        assert!(!state.consume_recent_picker_close());
        state.note_picker_closed();
        state.reset();
        assert!(!state.consume_recent_picker_close());
    }

    #[test]
    fn select_like_tool_allows_select_and_idle_node_tool() {
        use super::super::nodes::NodeToolMode;
        assert!(is_gradient_edit_tool(ToolKind::Select, NodeToolMode::Idle));
        assert!(is_gradient_edit_tool(ToolKind::Node, NodeToolMode::Idle));
        assert!(!is_gradient_edit_tool(ToolKind::Node, NodeToolMode::GetSocket));
        assert!(!is_gradient_edit_tool(ToolKind::Rectangle, NodeToolMode::Idle));
    }
}
