//! Core-agnostic Comic Grid painter for [`CanvasStage`](crate::canvas::CanvasStage).
//!
//! Renders evaluated convex panel polygons with circular cubic-Bézier corner fillets,
//! optional baked cover-fitted panel images, and uniform panel borders.

use std::sync::Arc;

use gpui::{
    Bounds, ContentMask, Corners, PathBuilder, Pixels, Point, RenderImage, Window, point, px,
};
use gpui_duckx_primitives::to_hsla;
use gpui_duckx_theme::Color;

/// Cover-fitted and polygon-masked image painted inside one Comic Grid panel.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasComicPanelImage {
    pub texture: Arc<RenderImage>,
    /// Duplicated edge-clamp border padding (in texels per side) baked into `texture`.
    pub edge_pad: u32,
    /// Stage-local destination bounds for the painted image (full cover-fitted rect when
    /// `clip_bounds` is `Some`, or the pre-baked panel texture bounds when `clip_bounds` is `None`).
    pub bounds: Bounds<Pixels>,
    /// Optional stage-local rectangular clip bounds for direct GPU cover-fit/pan/zoom rendering
    /// without CPU rebaking.
    pub clip_bounds: Option<Bounds<Pixels>>,
}

/// One panel polygon in stage-local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasComicPanel {
    pub vertices: Vec<Point<Pixels>>,
    pub corner_radius: Pixels,
    /// Optional per-panel fill override (`None` inherits [`CanvasComicGrid::fill`]).
    pub fill: Option<Color>,
    pub image: Option<CanvasComicPanelImage>,
    /// True when the panel references an image that is missing or cannot be decoded.
    pub broken: bool,
}

/// Core-agnostic view model for a Comic Grid object on [`CanvasStage`](crate::canvas::CanvasStage).
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasComicGrid {
    pub panels: Vec<CanvasComicPanel>,
    pub fill: Color,
    pub stroke: Color,
    pub border_width: Pixels,
}

fn build_rounded_polygon_path(
    path: &mut PathBuilder,
    stage: Bounds<Pixels>,
    vertices: &[Point<Pixels>],
    radius: Pixels,
) {
    let n = vertices.len();
    if n < 3 {
        return;
    }
    let stage_pt = |p: Point<Pixels>| point(stage.origin.x + p.x, stage.origin.y + p.y);
    if radius <= px(0.5) {
        path.move_to(stage_pt(vertices[0]));
        for v in &vertices[1..] {
            path.line_to(stage_pt(*v));
        }
        path.close();
        return;
    }

    let mut entries = Vec::with_capacity(n);
    let mut exits = Vec::with_capacity(n);
    let mut ctrl_as = Vec::with_capacity(n);
    let mut ctrl_bs = Vec::with_capacity(n);
    let mut curved = Vec::with_capacity(n);

    for i in 0..n {
        let prev = vertices[(i + n - 1) % n];
        let curr = vertices[i];
        let next = vertices[(i + 1) % n];

        let e0x = (prev.x - curr.x).as_f32();
        let e0y = (prev.y - curr.y).as_f32();
        let e1x = (next.x - curr.x).as_f32();
        let e1y = (next.y - curr.y).as_f32();
        let len0 = e0x.hypot(e0y);
        let len1 = e1x.hypot(e1y);
        if len0 < 0.001 || len1 < 0.001 {
            entries.push(curr);
            exits.push(curr);
            ctrl_as.push(curr);
            ctrl_bs.push(curr);
            curved.push(false);
            continue;
        }

        let (u0x, u0y) = (e0x / len0, e0y / len0);
        let (u1x, u1y) = (e1x / len1, e1y / len1);
        let dot = (u0x * u1x + u0y * u1y).clamp(-1.0, 1.0);
        let theta = dot.acos();
        let tan_half = (theta * 0.5).tan();
        if tan_half <= 1e-4 {
            entries.push(curr);
            exits.push(curr);
            ctrl_as.push(curr);
            ctrl_bs.push(curr);
            curved.push(false);
            continue;
        }

        let max_d = (len0.min(len1) * 0.5).max(0.0);
        let d = (radius.as_f32() / tan_half).min(max_d).max(0.0);
        let r_eff = d * tan_half;
        if r_eff <= 0.5 {
            entries.push(curr);
            exits.push(curr);
            ctrl_as.push(curr);
            ctrl_bs.push(curr);
            curved.push(false);
            continue;
        }

        let entry = point(curr.x + px(u0x * d), curr.y + px(u0y * d));
        let exit = point(curr.x + px(u1x * d), curr.y + px(u1y * d));
        let handle = (4.0 / 3.0) * r_eff * ((std::f32::consts::PI - theta) * 0.25).tan();
        let ctrl_a = point(entry.x - px(u0x * handle), entry.y - px(u0y * handle));
        let ctrl_b = point(exit.x - px(u1x * handle), exit.y - px(u1y * handle));

        entries.push(entry);
        exits.push(exit);
        ctrl_as.push(ctrl_a);
        ctrl_bs.push(ctrl_b);
        curved.push(true);
    }

    path.move_to(stage_pt(exits[0]));
    for i in 0..n {
        let next_i = (i + 1) % n;
        path.line_to(stage_pt(entries[next_i]));
        if curved[next_i] {
            // GPUI PathBuilder::cubic_bezier_to takes (end, control_a, control_b).
            path.cubic_bezier_to(
                stage_pt(exits[next_i]),
                stage_pt(ctrl_as[next_i]),
                stage_pt(ctrl_bs[next_i]),
            );
        }
    }
    path.close();
}

pub(crate) fn paint_canvas_comic_grid(
    stage: Bounds<Pixels>,
    comic: &CanvasComicGrid,
    window: &mut Window,
) {
    let stroke = to_hsla(comic.stroke);
    let draw_stroke = comic.border_width > px(0.0) && comic.stroke.a > 0.001;

    for panel in &comic.panels {
        if panel.vertices.len() < 3 {
            continue;
        }
        let panel_fill_color = panel.fill.unwrap_or(comic.fill);
        let draw_fill = panel_fill_color.a > 0.001;
        if draw_fill || panel.broken {
            let mut fill_path = PathBuilder::fill();
            build_rounded_polygon_path(&mut fill_path, stage, &panel.vertices, panel.corner_radius);
            if let Ok(path) = fill_path.build() {
                let panel_fill = if panel.broken {
                    let mut broken = comic.stroke;
                    broken.a = 0.28;
                    to_hsla(broken)
                } else {
                    to_hsla(panel_fill_color)
                };
                window.paint_path(path, panel_fill);
            }
        }
        if let Some(img) = &panel.image {
            let dst = Bounds {
                origin: point(
                    stage.origin.x + img.bounds.origin.x,
                    stage.origin.y + img.bounds.origin.y,
                ),
                size: img.bounds.size,
            };
            if let Some(clip) = img.clip_bounds {
                let clip_dst = Bounds {
                    origin: point(
                        stage.origin.x + clip.origin.x,
                        stage.origin.y + clip.origin.y,
                    ),
                    size: clip.size,
                };
                if panel.corner_radius > px(0.5) {
                    let visible = clip_dst.intersect(&dst);
                    if !visible.is_empty() {
                        let max_r = clip_dst.size.width.min(clip_dst.size.height) * 0.5;
                        let radius = panel.corner_radius.min(max_r);
                        let image_bounds = crate::clamped_image::clamped_image_bounds(
                            dst,
                            img.texture.size(0),
                            img.edge_pad,
                        );
                        let _ = window.paint_image(
                            visible,
                            image_bounds,
                            Corners::all(radius),
                            Arc::clone(&img.texture),
                            0,
                            false,
                        );
                    }
                } else {
                    let intersected = clip_dst.intersect(&window.content_mask().bounds);
                    if !intersected.is_empty() {
                        window.with_content_mask(
                            Some(ContentMask {
                                bounds: intersected,
                            }),
                            |window| {
                                crate::clamped_image::paint_clamped_image(
                                    window,
                                    dst,
                                    Corners::all(px(0.0)),
                                    Arc::clone(&img.texture),
                                    img.edge_pad,
                                );
                            },
                        );
                    }
                }
            } else {
                crate::clamped_image::paint_clamped_image(
                    window,
                    dst,
                    Corners::all(px(0.0)),
                    Arc::clone(&img.texture),
                    img.edge_pad,
                );
            }
        }
        if draw_stroke {
            let mut stroke_path = PathBuilder::stroke(comic.border_width);
            build_rounded_polygon_path(
                &mut stroke_path,
                stage,
                &panel.vertices,
                panel.corner_radius,
            );
            if let Ok(path) = stroke_path.build() {
                window.paint_path(path, stroke);
            }
        }
    }
}
