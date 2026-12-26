//! Interactive monotone cubic spline curve editor with optional background histogram.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, CursorStyle, DragMoveEvent, ElementId, Empty, IntoElement, MouseButton,
    ParentElement, PathBuilder, Pixels, Render, RenderOnce, Styled, Window, canvas, div, point,
    px,
};
use gpui_duckx_theme::{Color, Density, FrameTier, Theme};

use crate::theme_ext::{InteractionState, resolve_theme, to_hsla};

type PointsCallback = Rc<dyn Fn(Vec<[f32; 2]>, &mut Window, &mut App)>;

/// Optional normalized (`0.0..=1.0`) histogram bins rendered behind the curve grid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurveHistogram {
    pub r: Vec<f32>,
    pub g: Vec<f32>,
    pub b: Vec<f32>,
    pub luma: Vec<f32>,
}

#[derive(Clone)]
struct CurveDrag {
    id: ElementId,
    point_idx: Rc<Cell<Option<usize>>>,
}

struct EmptyCurveDragPreview;

impl Render for EmptyCurveDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Precomputed Fritsch-Carlson monotone cubic Hermite spline for zero-allocation evaluation.
struct MonotoneSpline<'a> {
    points: &'a [[f32; 2]],
    dxs: Vec<f32>,
    tangents: Vec<f32>,
}

impl<'a> MonotoneSpline<'a> {
    fn new(points: &'a [[f32; 2]]) -> Self {
        let n = points.len();
        if n <= 2 {
            return Self {
                points,
                dxs: Vec::new(),
                tangents: Vec::new(),
            };
        }

        let mut dxs = vec![0.0f32; n - 1];
        let mut slopes = vec![0.0f32; n - 1];
        for i in 0..(n - 1) {
            let dx = (points[i + 1][0] - points[i][0]).max(1e-6);
            dxs[i] = dx;
            slopes[i] = (points[i + 1][1] - points[i][1]) / dx;
        }

        let mut tangents = vec![0.0f32; n];
        tangents[0] = slopes[0];
        tangents[n - 1] = slopes[n - 2];
        for i in 1..(n - 1) {
            let s0 = slopes[i - 1];
            let s1 = slopes[i];
            if s0 * s1 <= 0.0 {
                tangents[i] = 0.0;
            } else {
                let w1 = 2.0 * dxs[i] + dxs[i - 1];
                let w2 = dxs[i] + 2.0 * dxs[i - 1];
                tangents[i] = (w1 + w2) / (w1 / s0 + w2 / s1);
            }
        }

        for i in 0..(n - 1) {
            let s = slopes[i];
            if s.abs() < 1e-6 {
                tangents[i] = 0.0;
                tangents[i + 1] = 0.0;
            } else {
                let a = tangents[i] / s;
                let b = tangents[i + 1] / s;
                let mag = a * a + b * b;
                if mag > 9.0 {
                    let tau = 3.0 / mag.sqrt();
                    tangents[i] = tau * a * s;
                    tangents[i + 1] = tau * b * s;
                }
            }
        }

        Self {
            points,
            dxs,
            tangents,
        }
    }

    fn eval(&self, x: f32) -> f32 {
        let points = self.points;
        let n = points.len();
        if n == 0 {
            return x.clamp(0.0, 1.0);
        }
        if n == 1 {
            return points[0][1].clamp(0.0, 1.0);
        }
        if x <= points[0][0] {
            return points[0][1].clamp(0.0, 1.0);
        }
        if x >= points[n - 1][0] {
            return points[n - 1][1].clamp(0.0, 1.0);
        }
        if n == 2 {
            let dx = (points[1][0] - points[0][0]).max(1e-6);
            let t = ((x - points[0][0]) / dx).clamp(0.0, 1.0);
            return (points[0][1] + t * (points[1][1] - points[0][1])).clamp(0.0, 1.0);
        }

        let mut seg = n - 2;
        for i in 0..(n - 1) {
            if x < points[i + 1][0] {
                seg = i;
                break;
            }
        }
        let h = self.dxs[seg];
        let t = ((x - points[seg][0]) / h).clamp(0.0, 1.0);
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        (h00 * points[seg][1]
            + h10 * h * self.tangents[seg]
            + h01 * points[seg + 1][1]
            + h11 * h * self.tangents[seg + 1])
            .clamp(0.0, 1.0)
    }
}

fn sanitize_local(mut pts: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    pts.retain(|p| p[0].is_finite() && p[1].is_finite());
    for p in &mut pts {
        p[0] = p[0].clamp(0.0, 1.0);
        p[1] = p[1].clamp(0.0, 1.0);
    }
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if pts.len() > 16 {
        pts.truncate(16);
    }
    if pts.len() < 2 {
        return vec![[0.0, 0.0], [1.0, 1.0]];
    }
    pts
}

/// Interactive tone curve widget (`CurveEditor`).
#[derive(IntoElement)]
pub struct CurveEditor {
    id: ElementId,
    points: Vec<[f32; 2]>,
    curve_color: Option<Color>,
    histogram: Option<CurveHistogram>,
    grid_divisions: usize,
    height: Pixels,
    disabled: bool,
    force_state: Option<InteractionState>,
    on_change: Option<PointsCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl CurveEditor {
    pub fn new(id: impl Into<ElementId>, points: Vec<[f32; 2]>) -> Self {
        Self {
            id: id.into(),
            points: sanitize_local(points),
            curve_color: None,
            histogram: None,
            grid_divisions: 4,
            height: px(148.0),
            disabled: false,
            force_state: None,
            on_change: None,
            theme: None,
            density: None,
        }
    }

    pub fn curve_color(mut self, color: Color) -> Self {
        self.curve_color = Some(color);
        self
    }

    pub fn histogram(mut self, histogram: Option<CurveHistogram>) -> Self {
        self.histogram = histogram;
        self
    }

    pub fn grid_divisions(mut self, divisions: usize) -> Self {
        self.grid_divisions = divisions.clamp(2, 8);
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = height;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    pub fn on_change(
        mut self,
        cb: impl Fn(Vec<[f32; 2]>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }

    fn norm_from_pos(pos_x: f32, pos_y: f32, bounds: Bounds<Pixels>, pad: f32) -> [f32; 2] {
        let w = (bounds.size.width.as_f32() - pad * 2.0).max(1.0);
        let h = (bounds.size.height.as_f32() - pad * 2.0).max(1.0);
        let x = ((pos_x - (bounds.origin.x.as_f32() + pad)) / w).clamp(0.0, 1.0);
        let y = (1.0 - (pos_y - (bounds.origin.y.as_f32() + pad)) / h).clamp(0.0, 1.0);
        [x, y]
    }
}

impl RenderOnce for CurveEditor {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _density) = resolve_theme(cx, self.theme, self.density);
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let interactive = !is_disabled && self.force_state.is_none();
        let curve_color = self.curve_color.unwrap_or(theme.text.primary);
        let grid_color = theme.border;
        let diag_color = theme.text.muted.opacity(0.28);
        let hist_color = theme.text.muted.opacity(0.18);
        let handle_fill = theme.field.bg;
        let divisions = self.grid_divisions;
        let pts_paint = self.points.clone();
        let pts_down = self.points.clone();
        let pts_right = self.points.clone();
        let pts_drag = self.points.clone();
        let histogram = self.histogram;
        let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let active_drag_idx: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
        let bounds_writer = bounds_cell.clone();
        let scale = (self.height.as_f32() / 148.0).clamp(0.3, 3.0);
        let pad = (6.0 * scale).clamp(2.0, 14.0);
        let grid_stroke = (1.0 * scale).clamp(0.5, 2.0);
        let curve_stroke = (2.0 * scale).clamp(1.0, 4.0);
        let handle_r = (4.5 * scale).clamp(2.0, 8.0);
        let handle_border = (1.5 * scale).clamp(0.75, 3.0);
        let radius = theme.frame.radius(FrameTier::Small);

        let painter = canvas(
            move |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                bounds_writer.set(Some(bounds));
                let x0 = bounds.origin.x.as_f32() + pad;
                let y0 = bounds.origin.y.as_f32() + pad;
                let w = (bounds.size.width.as_f32() - pad * 2.0).max(1.0);
                let h = (bounds.size.height.as_f32() - pad * 2.0).max(1.0);

                // Grid lines.
                for i in 1..divisions {
                    let frac = i as f32 / divisions as f32;
                    let mut vb = PathBuilder::stroke(px(grid_stroke));
                    vb.move_to(point(px(x0 + w * frac), px(y0)));
                    vb.line_to(point(px(x0 + w * frac), px(y0 + h)));
                    if let Ok(path) = vb.build() {
                        window.paint_path(path, to_hsla(grid_color));
                    }
                    let mut hb = PathBuilder::stroke(px(grid_stroke));
                    hb.move_to(point(px(x0), px(y0 + h * frac)));
                    hb.line_to(point(px(x0 + w), px(y0 + h * frac)));
                    if let Ok(path) = hb.build() {
                        window.paint_path(path, to_hsla(grid_color));
                    }
                }

                // Identity diagonal.
                let mut db = PathBuilder::stroke(px(grid_stroke));
                db.move_to(point(px(x0), px(y0 + h)));
                db.line_to(point(px(x0 + w), px(y0)));
                if let Ok(path) = db.build() {
                    window.paint_path(path, to_hsla(diag_color));
                }

                // Background histogram polygon.
                if let Some(ref hist) = histogram
                    && hist.luma.len() >= 2
                {
                    let len = hist.luma.len();
                    let mut fb = PathBuilder::fill();
                    fb.move_to(point(px(x0), px(y0 + h)));
                    for (i, &val) in hist.luma.iter().enumerate() {
                        let fx = i as f32 / (len - 1) as f32;
                        let fy = val.clamp(0.0, 1.0);
                        fb.line_to(point(px(x0 + fx * w), px(y0 + (1.0 - fy) * h)));
                    }
                    fb.line_to(point(px(x0 + w), px(y0 + h)));
                    fb.close();
                    if let Ok(path) = fb.build() {
                        window.paint_path(path, to_hsla(hist_color));
                    }
                }

                // Spline curve stroke (tangents precomputed once per frame).
                const SAMPLES: usize = 64;
                let spline = MonotoneSpline::new(&pts_paint);
                let mut cb = PathBuilder::stroke(px(curve_stroke));
                for i in 0..=SAMPLES {
                    let fx = i as f32 / SAMPLES as f32;
                    let fy = spline.eval(fx);
                    let p = point(px(x0 + fx * w), px(y0 + (1.0 - fy) * h));
                    if i == 0 {
                        cb.move_to(p);
                    } else {
                        cb.line_to(p);
                    }
                }
                if let Ok(path) = cb.build() {
                    window.paint_path(path, to_hsla(curve_color));
                }

                // Control point handles.
                for p in &pts_paint {
                    let cx_p = x0 + p[0] * w;
                    let cy_p = y0 + (1.0 - p[1]) * h;
                    let b = Bounds {
                        origin: point(px(cx_p - handle_r), px(cy_p - handle_r)),
                        size: gpui::size(px(handle_r * 2.0), px(handle_r * 2.0)),
                    };
                    window.paint_quad(gpui::quad(
                        b,
                        px(handle_r),
                        to_hsla(handle_fill),
                        px(handle_border),
                        to_hsla(curve_color),
                        gpui::BorderStyle::Solid,
                    ));
                }
            },
        )
        .size_full();

        let drag_id = self.id.clone();
        let mut el = div()
            .id(self.id)
            .relative()
            .w_full()
            .h(self.height)
            .rounded(px(radius))
            .bg(to_hsla(theme.field.bg))
            .border_1()
            .border_color(to_hsla(theme.field.border))
            .overflow_hidden()
            .when(is_disabled, |d| d.opacity(0.42))
            .child(painter);

        if interactive {
            el = el.cursor(CursorStyle::Crosshair);
            if let Some(cb) = self.on_change {
                let cb_down = cb.clone();
                let cell_down = bounds_cell.clone();
                let drag_idx_down = active_drag_idx.clone();
                el = el.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    let Some(bounds) = cell_down.get() else {
                        return;
                    };
                    let npt = Self::norm_from_pos(ev.position.x.as_f32(), ev.position.y.as_f32(), bounds, pad);
                    let mut next = pts_down.clone();
                    // Check if user hit an existing point.
                    let mut hit: Option<(usize, f32)> = None;
                    for (i, p) in next.iter().enumerate() {
                        let d = ((p[0] - npt[0]).powi(2) + (p[1] - npt[1]).powi(2)).sqrt();
                        if d < 0.08 && hit.is_none_or(|(_, best)| d < best) {
                            hit = Some((i, d));
                        }
                    }
                    let idx = if let Some((i, _)) = hit {
                        if ev.click_count >= 2 {
                            if i == 0 {
                                next[0] = [0.0, 0.0];
                            } else if i + 1 == next.len() {
                                let last = next.len() - 1;
                                next[last] = [1.0, 1.0];
                            } else if next.len() > 2 {
                                next.remove(i);
                            }
                            cb_down(next, window, cx);
                            return;
                        }
                        i
                    } else if next.len() < 16 {
                        let insert_pos = next
                            .iter()
                            .position(|p| p[0] > npt[0])
                            .unwrap_or(next.len());
                        next.insert(insert_pos, npt);
                        cb_down(next, window, cx);
                        insert_pos
                    } else {
                        return;
                    };
                    drag_idx_down.set(Some(idx));
                });

                let cb_right = cb.clone();
                let cell_right = bounds_cell;
                el = el.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                    cx.stop_propagation();
                    let Some(bounds) = cell_right.get() else {
                        return;
                    };
                    let npt = Self::norm_from_pos(ev.position.x.as_f32(), ev.position.y.as_f32(), bounds, pad);
                    let mut next = pts_right.clone();
                    if next.len() <= 2 {
                        return;
                    }
                    if let Some((i, _)) = next
                        .iter()
                        .enumerate()
                        .skip(1)
                        .take(next.len().saturating_sub(2))
                        .map(|(i, p)| (i, ((p[0] - npt[0]).powi(2) + (p[1] - npt[1]).powi(2)).sqrt()))
                        .filter(|&(_, d)| d < 0.09)
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                    {
                        next.remove(i);
                        cb_right(next, window, cx);
                    }
                });

                let drag_id_start = drag_id.clone();
                let drag_idx_start = active_drag_idx;
                el = el.on_drag(
                    CurveDrag {
                        id: drag_id_start,
                        point_idx: drag_idx_start,
                    },
                    move |_, _, _, cx| cx.new(|_| EmptyCurveDragPreview),
                );
                let cb_move = cb;
                el = el.on_drag_move::<CurveDrag>(
                    move |ev: &DragMoveEvent<CurveDrag>, window, cx| {
                        let drag = ev.drag(cx);
                        if drag.id != drag_id {
                            return;
                        }
                        let npt = Self::norm_from_pos(
                            ev.event.position.x.as_f32(),
                            ev.event.position.y.as_f32(),
                            ev.bounds,
                            pad,
                        );
                        let mut next = pts_drag.clone();
                        // Keep dragging the point grabbed at mouse-down so it never jumps to a neighbor.
                        let idx = match drag.point_idx.get() {
                            Some(i) if i < next.len() => i,
                            _ => {
                                let Some((i, _)) = next
                                    .iter()
                                    .enumerate()
                                    .map(|(i, p)| {
                                        (
                                            i,
                                            ((p[0] - npt[0]).powi(2) + (p[1] - npt[1]).powi(2))
                                                .sqrt(),
                                        )
                                    })
                                    .min_by(|a, b| a.1.total_cmp(&b.1))
                                else {
                                    return;
                                };
                                drag.point_idx.set(Some(i));
                                i
                            }
                        };
                        let min_x = if idx == 0 { 0.0 } else { next[idx - 1][0] + 0.01 };
                        let max_x = if idx + 1 == next.len() {
                            1.0
                        } else {
                            next[idx + 1][0] - 0.01
                        };
                        next[idx] = [npt[0].clamp(min_x, max_x.max(min_x)), npt[1].clamp(0.0, 1.0)];
                        cb_move(next, window, cx);
                    },
                );
            }
        }

        el
    }
}

#[cfg(test)]
mod tests {
    use super::MonotoneSpline;

    #[test]
    fn monotone_spline_handles_degenerate_and_multi_point_curves() {
        let empty = MonotoneSpline::new(&[]);
        assert!((empty.eval(0.25) - 0.25).abs() < 1e-6);

        let single = MonotoneSpline::new(&[[0.5, 0.7]]);
        assert!((single.eval(0.0) - 0.7).abs() < 1e-6);
        assert!((single.eval(1.0) - 0.7).abs() < 1e-6);

        let line = MonotoneSpline::new(&[[0.0, 0.0], [1.0, 1.0]]);
        assert!((line.eval(0.0) - 0.0).abs() < 1e-6);
        assert!((line.eval(0.5) - 0.5).abs() < 1e-6);
        assert!((line.eval(1.0) - 1.0).abs() < 1e-6);

        let s_curve = MonotoneSpline::new(&[[0.0, 0.0], [0.25, 0.15], [0.75, 0.85], [1.0, 1.0]]);
        assert!((s_curve.eval(0.0) - 0.0).abs() < 1e-6);
        assert!((s_curve.eval(0.25) - 0.15).abs() < 1e-6);
        assert!((s_curve.eval(0.75) - 0.85).abs() < 1e-6);
        assert!((s_curve.eval(1.0) - 1.0).abs() < 1e-6);
        assert!(s_curve.eval(0.5) > 0.4 && s_curve.eval(0.5) < 0.6);
    }
}
