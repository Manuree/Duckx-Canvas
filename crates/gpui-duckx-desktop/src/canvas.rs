//! Canvas surface: background, minor/major workspace grid, and axis-aligned shapes.
//!
//! The stage does not own a document. A parent projects world objects into
//! [`CanvasShape`]s and turns pointer events into operators.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, CursorStyle, Edges, ExternalPaths, FillOptions,
    FillRule as GpuiFillRule, Font, FontFeatures, FontStyle, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, PathStyle, Pixels,
    Point, RenderImage, RenderOnce, ScrollDelta, ScrollEvent, SharedString, Size,
    StrikethroughStyle, StrokeOptions, Styled, TextAlign, TextRun, Window, canvas, div, fill,
    point, px, quad, size, transparent_black,
};
use gpui_duckx_primitives::{resolve_theme, shadow_from_spec, to_hsla};
use gpui_duckx_theme::{Color, Density, Elevation, GridStyle, ShadowSpec, Theme};
use image::{Frame as ImageFrame, ImageBuffer, Rgba as ImageRgba};
use lyon_tessellation::{LineCap, LineJoin};
use smallvec::SmallVec;

use crate::canvas_ascii::{CanvasAsciiArtboard, render_canvas_ascii_artboard};
use crate::canvas_comic::{CanvasComicGrid, paint_canvas_comic_grid};
use crate::canvas_copy_files::{CanvasCopyFiles, render_canvas_copy_files};
use crate::canvas_document::{CanvasDocument, render_canvas_document};
use crate::canvas_scheduled_tasks::{CanvasScheduledTasks, render_canvas_scheduled_tasks};
use crate::canvas_color_palette::{CanvasColorPalette, render_canvas_color_palette};
use crate::canvas_todo::{CanvasTodoList, render_canvas_todo_list};
use crate::selection::box_corners;

/// Visual loading progress bar painted centered inside an image placeholder [`CanvasShape`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasImageLoading {
    /// `Some(0.0..=1.0)` for determinate progress; `None` for an indeterminate sliding bar.
    pub progress: Option<f32>,
    /// Normalized `0.0..=1.0` animation phase for indeterminate motion.
    pub phase: f32,
    /// Background track color for the mini progress bar.
    pub track_color: Color,
    /// Active fill color for the mini progress bar.
    pub fill_color: Color,
}

/// One painted shape in stage-local pixels. Later entries paint in front.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasShape {
    pub id: SharedString,
    pub origin: Point<Pixels>,
    pub size: Size<Pixels>,
    /// Clockwise screen degrees around the box center. `0` paints an axis-aligned quad.
    pub rotation_degrees: f32,
    pub corner_radius: Pixels,
    pub fill: Color,
    /// Stroke around the box. A width of zero or a transparent color skips it.
    pub stroke: Color,
    pub stroke_width: Pixels,
    pub stroke_dashed: bool,
    /// Dash and gap in stage pixels. Used when `stroke_dashed` is set and the
    /// shape paints from `outline`. Zero falls back to 6 and 4.
    pub dash_length: Pixels,
    pub dash_gap: Pixels,
    /// Decoded picture. When rotation is near zero it fills `origin`/`size`.
    /// A rotated shape expects this texture already baked into the axis-aligned
    /// bounds of the rotated box, with transparent corners.
    pub image: Option<Arc<RenderImage>>,
    /// Active frame index for multi-frame `RenderImage`s (`0` for static images).
    pub image_frame_index: usize,
    /// Duplicated edge-clamp border padding (in texels per side) baked into `image`
    /// so GPUI's shared-atlas sampler never leaks transparent black at borders.
    pub image_edge_pad: u32,
    /// Multiplies paint opacity for `image` (and image placeholders). `1.0` is opaque.
    pub opacity: f32,
    /// When `image` is still loading/decoding, paints an inline progress bar on the placeholder.
    pub loading: Option<CanvasImageLoading>,
    /// Glyphs painted inside the box, inset by the label's padding.
    pub label: Option<CanvasLabel>,
    /// Screen-space cubic outline. When set, fill and stroke follow these points
    /// instead of the box. Images and text leave this empty.
    pub outline: Option<CanvasOutline>,
    /// Stage-local freehand ink strokes. When non-empty, paints round-capped strokes
    /// and hit-tests along stroke geometry rather than the bounding box.
    pub strokes: Vec<CanvasStroke>,
    /// Stage-local straight line or arrow segment.
    pub line: Option<CanvasLine>,
    /// Stage-local smooth connector. Painted behind later shapes.
    pub flow: Option<CanvasFlow>,
    /// Optional 1-bit alpha hit-mask (row-major, bit-packed LSB-first) in the
    /// shape's image paint bounds. When set (and no `line`/`strokes`/`outline`
    /// applies), hit-testing checks opaque mask texels instead of the quad.
    pub hit_mask: Option<CanvasHitMask>,
    /// Code block or Markdown document card rendered inside the card frame.
    pub document: Option<CanvasDocument>,
    /// Interactive Todo List card rendered inside the card frame.
    pub todo: Option<CanvasTodoList>,
    /// Interactive Color Palette card rendered inside the card frame.
    pub color_palette: Option<CanvasColorPalette>,
    /// Interactive Scheduled Tasks (Gantt timeline) card rendered inside the card frame.
    pub scheduled_tasks: Option<CanvasScheduledTasks>,
    /// Interactive Copy Files card rendered inside the card frame.
    pub copy_files: Option<CanvasCopyFiles>,
    /// Interactive Ascii Artboard card rendered inside the card frame.
    pub ascii_artboard: Option<CanvasAsciiArtboard>,
    /// Comic Grid panels rendered with rounded polygon fills, images, and borders.
    pub comic_grid: Option<CanvasComicGrid>,
    /// When `true`, paints a subtle drop shadow behind axis-aligned card frames.
    pub shadow: bool,
    /// Fill masks, outermost first. The shape paints only inside every mask,
    /// and hits fail where any mask fill misses.
    pub clip_masks: Vec<CanvasOutline>,
}

/// One straight line or arrow segment in stage-local pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasLine {
    pub start: Point<Pixels>,
    pub end: Point<Pixels>,
    pub color: Color,
    pub width: Pixels,
    pub dashed: bool,
    pub dash_length: Pixels,
    pub dash_gap: Pixels,
    pub arrow_start: bool,
    pub arrow_end: bool,
    pub arrow_size_ratio: f32,
}

/// One smooth connector in stage-local pixels. `p0`/`p3` are the ends and
/// `p1`/`p2` are the cubic controls, matching a node wire.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasFlow {
    pub p0: Point<Pixels>,
    pub p1: Point<Pixels>,
    pub p2: Point<Pixels>,
    pub p3: Point<Pixels>,
    pub color: Color,
    pub width: Pixels,
    pub dashed: bool,
    pub dash_length: Pixels,
    pub dash_gap: Pixels,
    pub arrow_start: bool,
    pub arrow_end: bool,
    pub arrow_size_ratio: f32,
    pub label: Option<SharedString>,
}

/// One freehand ink stroke in stage-local pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasStroke {
    pub points: Vec<Point<Pixels>>,
    pub color: Color,
    pub width: Pixels,
    pub dashed: bool,
    pub dash_length: Pixels,
    pub dash_gap: Pixels,
}

/// Fill rule for multi-contour [`CanvasOutline`] painting and hit-testing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasFillRule {
    #[default]
    EvenOdd,
    NonZero,
}

/// Stroke endpoint cap style for [`CanvasOutline`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasStrokeCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// Stroke corner join style for [`CanvasOutline`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasStrokeJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// How a [`CanvasOutline`]'s stroke aligns relative to closed contour boundaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasStrokeAlign {
    #[default]
    Center,
    Inner,
    Outer,
}

/// One anchor in stage pixels. Handle fields are screen positions, not offsets.
/// `None` means the handle sits on the anchor.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasOutlinePoint {
    pub anchor: Point<Pixels>,
    pub handle_in: Option<Point<Pixels>>,
    pub handle_out: Option<Point<Pixels>>,
}

/// One open or closed cubic contour inside a [`CanvasOutline`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasOutlineContour {
    pub points: Vec<CanvasOutlinePoint>,
    pub closed: bool,
}

/// Multi-contour cubic outline in stage pixels, before the stage origin is added.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasOutline {
    pub contours: Vec<CanvasOutlineContour>,
    pub fill_rule: CanvasFillRule,
    pub stroke_cap: CanvasStrokeCap,
    pub stroke_join: CanvasStrokeJoin,
    pub stroke_miter_limit: f32,
    pub stroke_align: CanvasStrokeAlign,
    /// Pre-expanded filled stroke band in stage pixels for `Inner` / `Outer` strokes.
    pub stroke_geometry: Option<Box<CanvasOutline>>,
}

impl CanvasOutline {
    /// Builds a single-contour outline with default fill rule (`EvenOdd`) and stroke styles.
    pub fn single(points: Vec<CanvasOutlinePoint>, closed: bool) -> Self {
        Self {
            contours: vec![CanvasOutlineContour { points, closed }],
            fill_rule: CanvasFillRule::EvenOdd,
            stroke_cap: CanvasStrokeCap::Butt,
            stroke_join: CanvasStrokeJoin::Miter,
            stroke_miter_limit: 4.0,
            stroke_align: CanvasStrokeAlign::Center,
            stroke_geometry: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.contours.iter().all(|c| c.points.is_empty())
    }
}

/// Inline style override covering a UTF-8 byte range `start..end` within [`CanvasLabel::content`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasTextSpan {
    pub start: usize,
    pub end: usize,
    pub color: Option<Color>,
    pub weight: Option<f32>,
    pub italic: Option<bool>,
    pub strikethrough: Option<bool>,
}

/// Pre-culled vector glyph fill run for large [`CanvasLabel`] text.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasLabelVectorRun {
    pub color: Color,
    pub outline: CanvasOutline,
}

/// Text painted inside a [`CanvasShape`]. Sizes are already in stage pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasLabel {
    pub content: SharedString,
    pub font_family: SharedString,
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub color: Color,
    pub padding_x: Pixels,
    pub padding_y: Pixels,
    pub weight: f32,
    pub italic: bool,
    pub strikethrough: bool,
    pub align: CanvasTextAlign,
    pub spans: Vec<CanvasTextSpan>,
    /// Optional cached/per-glyph vector runs replacing bitmap `shape_text` at large screen sizes.
    /// `Some(vec![])` indicates every glyph was culled outside the visible viewport.
    pub vector_runs: Option<Vec<CanvasLabelVectorRun>>,
}

/// Horizontal alignment for [`CanvasLabel`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasTextAlign {
    Left,
    Center,
    Right,
    Justify,
}

impl CanvasTextAlign {
    fn gpui(self) -> TextAlign {
        match self {
            Self::Left | Self::Justify => TextAlign::Left,
            Self::Center => TextAlign::Center,
            Self::Right => TextAlign::Right,
        }
    }
}

/// Screen-space grid. `origin` is the stage position of one grid intersection
/// (usually the projection of world `(0, 0)`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasGrid {
    pub step: Pixels,
    pub origin: Point<Pixels>,
    pub style: GridStyle,
}

impl CanvasGrid {
    pub fn new(step: Pixels, origin: Point<Pixels>) -> Self {
        Self {
            step,
            origin,
            style: GridStyle::Lines,
        }
    }

    pub fn with_style(mut self, style: GridStyle) -> Self {
        self.style = style;
        self
    }
}

/// Mouse button behind a [`CanvasPointer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
}

/// Pointer event in stage-local pixels. `hit` is the front-most shape under the point.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasPointer {
    pub position: Point<Pixels>,
    pub hit: Option<SharedString>,
    /// Shift was held, so a select tool click toggles membership instead of replacing it.
    pub shift: bool,
    /// Alt was held.
    pub alt: bool,
    /// Platform click count. `2` is a double-click. Move and up events report `1`.
    pub click_count: usize,
    pub button: PointerButton,
}

/// Compact 1-bit alpha hit mask (row-major, LSB-first bit-packed) for shapes
/// with transparent regions such as rasterized SVGs and alpha-channel images.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasHitMask {
    pub width: u32,
    pub height: u32,
    pub bits: Arc<[u8]>,
    /// When `false`, maps against pre-rotated `image_paint_bounds` (SVGs, Clip Groups).
    /// When `true`, maps against unrotated shape local bounds with inverse rotation.
    pub local_space: bool,
    /// Screen-pixel hit tolerance around solid texels.
    pub tolerance_px: u8,
}

impl CanvasHitMask {
    /// Builds a downsampled 1-bit alpha hit mask from straight or premultiplied
    /// BGRA pixel data (`[B, G, R, A]`), using OR-pooling so thin 1px strokes
    /// survive downsampling up to `max_edge`.
    pub fn from_bgra_alpha(
        src_w: u32,
        src_h: u32,
        bgra: &[u8],
        max_edge: u32,
        alpha_threshold: u8,
    ) -> Option<Self> {
        if src_w == 0 || src_h == 0 || max_edge == 0 {
            return None;
        }
        let expected_len = (src_w as usize)
            .checked_mul(src_h as usize)?
            .checked_mul(4)?;
        if bgra.len() < expected_len {
            return None;
        }
        let long = src_w.max(src_h);
        let (dst_w, dst_h) = if long <= max_edge {
            (src_w, src_h)
        } else {
            let scale = max_edge as f32 / long as f32;
            (
                ((src_w as f32 * scale).round() as u32).clamp(1, max_edge),
                ((src_h as f32 * scale).round() as u32).clamp(1, max_edge),
            )
        };
        let total_bits = (dst_w as usize).checked_mul(dst_h as usize)?;
        let mut bits = vec![0u8; total_bits.div_ceil(8)];
        let src_w_usize = src_w as usize;
        let dst_w_u64 = dst_w as u64;
        let dst_h_u64 = dst_h as u64;
        let src_w_u64 = src_w as u64;
        let src_h_u64 = src_h as u64;
        for sy in 0..src_h as usize {
            let dy = (((sy as u64 * dst_h_u64) / src_h_u64).min(dst_h_u64 - 1)) as usize;
            let row_off = sy * src_w_usize;
            let dst_row = dy * dst_w as usize;
            for sx in 0..src_w_usize {
                let a = bgra[(row_off + sx) * 4 + 3];
                if a > alpha_threshold {
                    let dx = (((sx as u64 * dst_w_u64) / src_w_u64).min(dst_w_u64 - 1)) as usize;
                    let idx = dst_row + dx;
                    bits[idx >> 3] |= 1 << (idx & 7);
                }
            }
        }
        Some(Self {
            width: dst_w,
            height: dst_h,
            bits: Arc::from(bits),
            local_space: false,
            tolerance_px: 4,
        })
    }

    /// Wraps a pre-packed row-major LSB-first 1-bit alpha mask evaluated in the
    /// shape's unrotated local bounds (applying inverse rotation at hit-test time).
    pub fn from_packed_local(
        width: u32,
        height: u32,
        bits: Arc<[u8]>,
        tolerance_px: u8,
    ) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let total_bits = (width as usize).checked_mul(height as usize)?;
        if bits.len() < total_bits.div_ceil(8) {
            return None;
        }
        Some(Self {
            width,
            height,
            bits,
            local_space: true,
            tolerance_px,
        })
    }

    /// Returns whether the texel at `(x, y)` is marked solid in this hit mask.
    pub fn is_set(&self, x: u32, y: u32) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        let byte_idx = idx >> 3;
        byte_idx < self.bits.len() && (self.bits[byte_idx] & (1 << (idx & 7))) != 0
    }
}

/// Front-most shape whose geometry (line, ink strokes, vector outline, hit mask, or bounds)
/// contains `(x, y)`.
pub fn hit_test_shapes(x: f32, y: f32, shapes: &[CanvasShape]) -> Option<SharedString> {
    shapes.iter().rev().find_map(|shape| {
        if !crate::canvas_clip_mask::point_in_all_clip_masks(x, y, &shape.clip_masks) {
            return None;
        }
        let hit = if let Some(flow) = &shape.flow {
            hit_test_flow(x, y, flow)
        } else if let Some(line) = &shape.line {
            hit_test_line(x, y, line)
        } else if !shape.strokes.is_empty() {
            hit_test_strokes(x, y, &shape.strokes)
        } else if let Some(outline) = &shape.outline
            && shape.label.is_none()
        {
            hit_test_outline(x, y, shape, outline)
        } else if let Some(mask) = &shape.hit_mask {
            hit_test_mask(x, y, shape, mask)
        } else {
            point_in_quad(x, y, shape_corners(shape))
        };
        hit.then(|| shape.id.clone())
    })
}

fn line_arrow_geometry(line: &CanvasLine) -> Option<(f32, f32, f32, f32)> {
    let dx = (line.end.x - line.start.x).as_f32();
    let dy = (line.end.y - line.start.y).as_f32();
    let len = dx.hypot(dy);
    if len <= 0.01 {
        return None;
    }
    let half_len = (line.width.as_f32() * line.arrow_size_ratio * 0.5).max(0.0);
    let half_w = half_len * 2.0 / 3.0_f32.sqrt();
    Some((dx / len, dy / len, half_len, half_w))
}

fn arrow_triangle(
    anchor: Point<Pixels>,
    out_x: f32,
    out_y: f32,
    half_len: f32,
    half_w: f32,
) -> [Point<Pixels>; 3] {
    let tip = point(
        anchor.x + px(half_len * out_x),
        anchor.y + px(half_len * out_y),
    );
    let base_c = point(
        anchor.x - px(half_len * out_x),
        anchor.y - px(half_len * out_y),
    );
    let left = point(
        base_c.x + px(-out_y * half_w),
        base_c.y + px(out_x * half_w),
    );
    let right = point(
        base_c.x + px(out_y * half_w),
        base_c.y + px(-out_x * half_w),
    );
    [tip, left, right]
}

fn point_in_triangle(x: f32, y: f32, tri: [Point<Pixels>; 3]) -> bool {
    let sign = |p1: Point<Pixels>, p2: Point<Pixels>| -> f32 {
        (x - p2.x.as_f32()) * (p1.y.as_f32() - p2.y.as_f32())
            - (p1.x.as_f32() - p2.x.as_f32()) * (y - p2.y.as_f32())
    };
    let d1 = sign(tri[0], tri[1]);
    let d2 = sign(tri[1], tri[2]);
    let d3 = sign(tri[2], tri[0]);
    let has_neg = (d1 < 0.0) || (d2 < 0.0) || (d3 < 0.0);
    let has_pos = (d1 > 0.0) || (d2 > 0.0) || (d3 > 0.0);
    !(has_neg && has_pos)
}

fn hit_test_line(x: f32, y: f32, line: &CanvasLine) -> bool {
    let threshold = 8.0_f32 + line.width.as_f32().max(0.0) * 0.5;
    let ax = line.start.x.as_f32();
    let ay = line.start.y.as_f32();
    let bx = line.end.x.as_f32();
    let by = line.end.y.as_f32();
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    let dist_sq = if len_sq <= f32::EPSILON {
        let qx = x - ax;
        let qy = y - ay;
        qx * qx + qy * qy
    } else {
        let t = (((x - ax) * dx + (y - ay) * dy) / len_sq).clamp(0.0, 1.0);
        let qx = x - (ax + t * dx);
        let qy = y - (ay + t * dy);
        qx * qx + qy * qy
    };
    if dist_sq <= threshold * threshold {
        return true;
    }
    if (line.arrow_start || line.arrow_end)
        && let Some((ux, uy, half_len, half_w)) = line_arrow_geometry(line)
        && half_len > 0.0
    {
        if line.arrow_start
            && point_in_triangle(x, y, arrow_triangle(line.start, -ux, -uy, half_len, half_w))
        {
            return true;
        }
        if line.arrow_end
            && point_in_triangle(x, y, arrow_triangle(line.end, ux, uy, half_len, half_w))
        {
            return true;
        }
    }
    false
}

fn hit_test_strokes(x: f32, y: f32, strokes: &[CanvasStroke]) -> bool {
    let base_threshold = 8.0_f32;
    for stroke in strokes {
        let t_stroke = base_threshold + stroke.width.as_f32() * 0.5;
        let t2 = t_stroke * t_stroke;
        if stroke.points.is_empty() {
            continue;
        }
        if stroke.points.len() == 1 {
            let p = stroke.points[0];
            let dx = x - p.x.as_f32();
            let dy = y - p.y.as_f32();
            if dx * dx + dy * dy <= t2 {
                return true;
            }
            continue;
        }
        let mut stroke_distance = 0.0_f32;
        for w in stroke.points.windows(2) {
            let ax = w[0].x.as_f32();
            let ay = w[0].y.as_f32();
            let bx = w[1].x.as_f32();
            let by = w[1].y.as_f32();
            let dx = bx - ax;
            let dy = by - ay;
            let len_sq = dx * dx + dy * dy;
            if len_sq <= f32::EPSILON {
                let qx = x - ax;
                let qy = y - ay;
                if qx * qx + qy * qy <= t2 {
                    return true;
                }
                continue;
            }
            let segment_len = len_sq.sqrt();
            let t = (((x - ax) * dx + (y - ay) * dy) / len_sq).clamp(0.0, 1.0);
            let px_proj = ax + t * dx;
            let py_proj = ay + t * dy;
            let qx = x - px_proj;
            let qy = y - py_proj;
            if qx * qx + qy * qy <= t2 {
                if !stroke.dashed {
                    return true;
                }
                let dash_length = stroke.dash_length.as_f32().max(1.0);
                let dash_gap = stroke.dash_gap.as_f32().max(1.0);
                let dash_period = dash_length + dash_gap;
                if dash_period <= f32::EPSILON {
                    return true;
                }
                let dash_pos = (stroke_distance + t * segment_len) % dash_period;
                if dash_pos <= dash_length {
                    return true;
                }
            }
            stroke_distance += segment_len;
        }
    }
    false
}

fn dist_sq_segment_coords(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> (f32, f32, f32) {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= f32::EPSILON {
        let qx = x - ax;
        let qy = y - ay;
        return (qx * qx + qy * qy, 0.0, 0.0);
    }
    let seg_len = len_sq.sqrt();
    let t = (((x - ax) * dx + (y - ay) * dy) / len_sq).clamp(0.0, 1.0);
    let qx = x - (ax + t * dx);
    let qy = y - (ay + t * dy);
    (qx * qx + qy * qy, t, seg_len)
}

pub(super) fn point_in_polygon_evenodd(x: f32, y: f32, polygon: &[(f32, f32)]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let (xi, yi) = polygon[i];
        let (xj, yj) = polygon[j];
        let denom = yj - yi;
        if denom.abs() > f32::EPSILON
            && ((yi > y) != (yj > y))
            && x < (xj - xi) * (y - yi) / denom + xi
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub(super) fn polygon_winding_number(x: f32, y: f32, polygon: &[(f32, f32)]) -> i32 {
    if polygon.len() < 3 {
        return 0;
    }
    let mut wn = 0i32;
    let n = polygon.len();
    for i in 0..n {
        let (x0, y0) = polygon[i];
        let (x1, y1) = polygon[(i + 1) % n];
        if y0 <= y {
            if y1 > y && (x1 - x0) * (y - y0) - (x - x0) * (y1 - y0) > 0.0 {
                wn += 1;
            }
        } else if y1 <= y && (x1 - x0) * (y - y0) - (x - x0) * (y1 - y0) < 0.0 {
            wn -= 1;
        }
    }
    wn
}

fn sample_cubic_xy(
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
    t: f32,
) -> (f32, f32) {
    let u = 1.0 - t;
    let u2 = u * u;
    let t2 = t * t;
    let b0 = u2 * u;
    let b1 = 3.0 * u2 * t;
    let b2 = 3.0 * u * t2;
    let b3 = t2 * t;
    (
        b0 * p0.0 + b1 * p1.0 + b2 * p2.0 + b3 * p3.0,
        b0 * p0.1 + b1 * p1.1 + b2 * p2.1 + b3 * p3.1,
    )
}

pub(super) fn flatten_contour_xy(contour: &CanvasOutlineContour) -> Vec<(f32, f32)> {
    let count = contour.points.len();
    if count == 0 {
        return Vec::new();
    }
    let to_xy = |p: Point<Pixels>| (p.x.as_f32(), p.y.as_f32());
    let mut flattened = Vec::with_capacity(count * 4);
    flattened.push(to_xy(contour.points[0].anchor));
    let segments = if contour.closed {
        count
    } else {
        count.saturating_sub(1)
    };
    for index in 0..segments {
        let current = &contour.points[index];
        let next = &contour.points[(index + 1) % count];
        if current.handle_out.is_none() && next.handle_in.is_none() {
            flattened.push(to_xy(next.anchor));
        } else {
            let p0 = to_xy(current.anchor);
            let p1 = to_xy(current.handle_out.unwrap_or(current.anchor));
            let p2 = to_xy(next.handle_in.unwrap_or(next.anchor));
            let p3 = to_xy(next.anchor);
            let poly_len = (p1.0 - p0.0).hypot(p1.1 - p0.1)
                + (p2.0 - p1.0).hypot(p2.1 - p1.1)
                + (p3.0 - p2.0).hypot(p3.1 - p2.1);
            let steps = ((poly_len / 6.0).ceil() as usize).clamp(8, 64);
            for step in 1..=steps {
                flattened.push(sample_cubic_xy(p0, p1, p2, p3, step as f32 / steps as f32));
            }
        }
    }
    flattened
}

fn hit_test_outline(x: f32, y: f32, shape: &CanvasShape, outline: &CanvasOutline) -> bool {
    if !outline.contours.iter().any(|c| c.points.len() >= 2) {
        return false;
    }
    let has_fill = shape.fill.a > 0.001;
    let has_stroke = shape.stroke.a > 0.001 && shape.stroke_width > px(0.0);
    if !has_fill && !has_stroke {
        return false;
    }
    if has_stroke
        && let Some(stroke_geom) = outline.stroke_geometry.as_deref()
        && crate::canvas_clip_mask::point_in_outline_fill(x, y, stroke_geom)
    {
        return true;
    }
    let sw = shape.stroke_width.as_f32();
    let stroke_threshold = if has_stroke {
        match outline.stroke_align {
            CanvasStrokeAlign::Center => 8.0_f32 + sw * 0.5,
            CanvasStrokeAlign::Inner => {
                if outline.stroke_geometry.is_some() {
                    8.0_f32
                } else {
                    8.0_f32 + sw * 0.5
                }
            }
            CanvasStrokeAlign::Outer => 8.0_f32 + sw,
        }
    } else {
        0.0
    };

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut expand = |pt: Point<Pixels>| {
        let px_f = pt.x.as_f32();
        let py_f = pt.y.as_f32();
        min_x = min_x.min(px_f);
        min_y = min_y.min(py_f);
        max_x = max_x.max(px_f);
        max_y = max_y.max(py_f);
    };
    for contour in &outline.contours {
        for pt in &contour.points {
            expand(pt.anchor);
            if let Some(h) = pt.handle_in {
                expand(h);
            }
            if let Some(h) = pt.handle_out {
                expand(h);
            }
        }
    }
    if x < min_x - stroke_threshold
        || x > max_x + stroke_threshold
        || y < min_y - stroke_threshold
        || y > max_y + stroke_threshold
    {
        return false;
    }

    let flattened_contours: Vec<(bool, Vec<(f32, f32)>)> = outline
        .contours
        .iter()
        .filter(|c| c.points.len() >= 2)
        .map(|c| (c.closed, flatten_contour_xy(c)))
        .collect();

    if has_fill
        && crate::canvas_clip_mask::point_in_flattened_fill(
            x,
            y,
            outline.fill_rule,
            &flattened_contours,
        )
    {
        return true;
    }
    if !has_stroke {
        return false;
    }

    let threshold_sq = stroke_threshold * stroke_threshold;
    let dash_length = if shape.dash_length > px(0.0) {
        shape.dash_length.as_f32().max(1.0)
    } else {
        6.0
    };
    let dash_gap = if shape.dash_gap > px(0.0) {
        shape.dash_gap.as_f32().max(1.0)
    } else {
        4.0
    };
    let dash_period = dash_length + dash_gap;

    for (closed, flattened) in &flattened_contours {
        let mut stroke_distance = 0.0_f32;
        let close_iter = closed
            .then(|| {
                flattened
                    .last()
                    .zip(flattened.first())
                    .map(|(&a, &b)| [a, b])
            })
            .flatten();
        for seg in flattened.windows(2).map(|w| [w[0], w[1]]).chain(close_iter) {
            let (ax, ay) = seg[0];
            let (bx, by) = seg[1];
            let (dist_sq, t, seg_len) = dist_sq_segment_coords(x, y, ax, ay, bx, by);
            if dist_sq <= threshold_sq {
                if !shape.stroke_dashed || dash_period <= f32::EPSILON {
                    return true;
                }
                let dash_pos = (stroke_distance + t * seg_len) % dash_period;
                if dash_pos <= dash_length {
                    return true;
                }
            }
            stroke_distance += seg_len;
        }
    }
    false
}

fn hit_test_mask(x: f32, y: f32, shape: &CanvasShape, mask: &CanvasHitMask) -> bool {
    if mask.width == 0 || mask.height == 0 {
        return false;
    }
    let tol = f32::from(mask.tolerance_px);
    let (bx, by, bw, bh, px, py) = if mask.local_space {
        let bx = shape.origin.x.as_f32();
        let by = shape.origin.y.as_f32();
        let bw = shape.size.width.as_f32();
        let bh = shape.size.height.as_f32();
        if !bw.is_finite() || !bh.is_finite() || bw <= 0.0 || bh <= 0.0 {
            return false;
        }
        let (px, py) = if shape.rotation_degrees.is_finite() && shape.rotation_degrees.abs() >= 1e-5
        {
            let cx = bx + bw * 0.5;
            let cy = by + bh * 0.5;
            let dx = x - cx;
            let dy = y - cy;
            let (sin, cos) = shape.rotation_degrees.to_radians().sin_cos();
            (dx * cos + dy * sin + cx, -dx * sin + dy * cos + cy)
        } else {
            (x, y)
        };
        (bx, by, bw, bh, px, py)
    } else {
        let bounds = image_paint_bounds(Bounds::default(), shape);
        let bx = bounds.origin.x.as_f32();
        let by = bounds.origin.y.as_f32();
        let bw = bounds.size.width.as_f32();
        let bh = bounds.size.height.as_f32();
        if !bw.is_finite() || !bh.is_finite() || bw <= 0.0 || bh <= 0.0 {
            return false;
        }
        (bx, by, bw, bh, x, y)
    };
    if px < bx - tol || px > bx + bw + tol || py < by - tol || py > by + bh + tol {
        return false;
    }

    let mw = mask.width as f32;
    let mh = mask.height as f32;
    let mx = (px - bx) * mw / bw;
    let my = (py - by) * mh / bh;
    let rx = (tol * mw / bw).clamp(0.0, 6.0);
    let ry = (tol * mh / bh).clamp(0.0, 6.0);
    let x0 = ((mx - rx).floor().max(0.0) as u32).min(mask.width - 1);
    let x1 = ((mx + rx).floor().max(0.0) as u32).min(mask.width - 1);
    let y0 = ((my - ry).floor().max(0.0) as u32).min(mask.height - 1);
    let y1 = ((my + ry).floor().max(0.0) as u32).min(mask.height - 1);

    let cell_w = bw / mw;
    let cell_h = bh / mh;
    let tol_sq = tol * tol;
    for iy in y0..=y1 {
        let ty0 = by + iy as f32 * cell_h;
        let ty1 = ty0 + cell_h;
        let dy = (ty0 - py).max(0.0).max(py - ty1);
        let dy_sq = dy * dy;
        if dy_sq > tol_sq {
            continue;
        }
        for ix in x0..=x1 {
            if !mask.is_set(ix, iy) {
                continue;
            }
            let tx0 = bx + ix as f32 * cell_w;
            let tx1 = tx0 + cell_w;
            let dx = (tx0 - px).max(0.0).max(px - tx1);
            if dx * dx + dy_sq <= tol_sq {
                return true;
            }
        }
    }
    false
}

pub(crate) fn shape_corners(shape: &CanvasShape) -> [Point<Pixels>; 4] {
    box_corners(shape.size.width, shape.size.height, shape.rotation_degrees)
        .map(|corner| point(shape.origin.x + corner.x, shape.origin.y + corner.y))
}

fn point_in_quad(x: f32, y: f32, corners: [Point<Pixels>; 4]) -> bool {
    let mut sign = 0.0;
    for index in 0..4 {
        let a = corners[index];
        let b = corners[(index + 1) % 4];
        let cross = (b.x.as_f32() - a.x.as_f32()) * (y - a.y.as_f32())
            - (b.y.as_f32() - a.y.as_f32()) * (x - a.x.as_f32());
        if cross.abs() < 1e-3 {
            continue;
        }
        let next = cross.signum();
        if sign == 0.0 {
            sign = next;
        } else if next != sign {
            return false;
        }
    }
    sign != 0.0
        || corners.iter().any(|corner| {
            (corner.x.as_f32() - x).abs() < 1e-3 && (corner.y.as_f32() - y).abs() < 1e-3
        })
}

/// Quantizes a zoom-scaled canvas icon pixel size to coarse buckets so
/// continuous zoom steps reuse GPUI rasterized SVG glyph cache entries.
pub(crate) fn quantize_canvas_icon_px(size: Pixels) -> Pixels {
    let raw = f32::from(size);
    if !raw.is_finite() || raw <= 0.0 {
        return px(0.0);
    }
    let quantized = if raw < 24.0 {
        let stepped = (raw / 2.0).round() * 2.0;
        if raw >= 4.0 {
            stepped.max(4.0)
        } else {
            stepped
        }
    } else if raw <= 64.0 {
        (raw / 4.0).round() * 4.0
    } else {
        (raw / 8.0).round() * 8.0
    };
    px(quantized)
}

type PointerCallback = Rc<dyn Fn(CanvasPointer, &mut Window, &mut App)>;
type ResizeCallback = Rc<dyn Fn(Size<Pixels>, &mut Window, &mut App)>;
type ScrollCallback = Rc<dyn Fn(Point<Pixels>, f32, &mut Window, &mut App)>;
type PanStartCallback = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type PanCallback = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type PanEndCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type FilesCallback = Rc<dyn Fn(Point<Pixels>, Vec<PathBuf>, &mut Window, &mut App)>;

/// Screen pixels of one base grid cell before the lattice coarsens.
const MINOR_SCREEN_MIN: f32 = 32.0;
/// One stronger line for every this many minor divisions.
const MAJOR_EVERY: i64 = 10;
const MAX_GRID_STROKES: u128 = 6000;
/// Share of `canvas.grid` composited over `canvas.bg`. The token is already a
/// light gray, so a low alpha disappears into the page.
const MINOR_OPACITY: f32 = 0.85;
const MAJOR_OPACITY: f32 = 1.0;

/// Fixed logical screen radius for dot grid intersections (never scales with zoom).
const DOT_RADIUS_PX: f32 = 1.5;
/// Upper bound on baked dot-tile texture edge in device pixels (strictly <= 512 shared-atlas limit).
const DOT_TILE_MAX_DEV_PX: f32 = 384.0;
const DOT_TILE_MAX_CELLS: u32 = 10;
/// When total visible dots are at or below this count, draw rounded quads directly.
const DOT_DIRECT_THRESHOLD: u128 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DotTileKey {
    tile_dev_px: u32,
    cells_per_side: u32,
    radius_dev_q16: u32,
    dot_bgra: [u8; 4],
}

struct CachedDotTile {
    key: DotTileKey,
    image: Arc<RenderImage>,
}

#[derive(Default)]
struct DotGridTileCache {
    entry: Option<CachedDotTile>,
}

impl DotGridTileCache {
    fn clear(&mut self, window: &mut Window) {
        if let Some(old) = self.entry.take() {
            let _ = window.drop_image(old.image);
        }
    }

    fn get_or_bake(
        &mut self,
        key: DotTileKey,
        r_dev: f32,
        window: &mut Window,
    ) -> Option<Arc<RenderImage>> {
        if let Some(cached) = self.entry.as_ref()
            && cached.key == key
        {
            return Some(cached.image.clone());
        }
        self.clear(window);
        let bgra = bake_dot_tile_bgra(key.tile_dev_px, key.cells_per_side, r_dev, key.dot_bgra);
        let buffer =
            ImageBuffer::<ImageRgba<u8>, _>::from_raw(key.tile_dev_px, key.tile_dev_px, bgra)?;
        let image = Arc::new(RenderImage::new(
            SmallVec::<[ImageFrame; 1]>::from_elem(ImageFrame::new(buffer), 1),
        ));
        self.entry = Some(CachedDotTile {
            key,
            image: image.clone(),
        });
        Some(image)
    }
}

fn dot_tile_params(minor: f32, scale: f32) -> Option<(u32, u32)> {
    let step_dev = minor * scale;
    if !step_dev.is_finite() || step_dev <= 0.0 || step_dev > DOT_TILE_MAX_DEV_PX {
        return None;
    }
    let cells = ((DOT_TILE_MAX_DEV_PX / step_dev).floor() as u32).clamp(1, DOT_TILE_MAX_CELLS);
    let tile_dev_px = ((cells as f32 * step_dev).round() as u32)
        .max(1)
        .min(DOT_TILE_MAX_DEV_PX as u32);
    Some((cells, tile_dev_px))
}

fn bake_dot_tile_bgra(
    tile_dev_px: u32,
    cells_per_side: u32,
    r_dev: f32,
    dot_bgra: [u8; 4],
) -> Vec<u8> {
    let size_px = tile_dev_px as usize;
    let total = size_px * size_px * 4;
    let mut bgra = Vec::with_capacity(total);
    // Pre-fill transparent pixels with the dot's RGB so bilinear sampling never produces dark halos.
    let fill_px = [dot_bgra[0], dot_bgra[1], dot_bgra[2], 0];
    for _ in 0..(size_px * size_px) {
        bgra.extend_from_slice(&fill_px);
    }
    if tile_dev_px == 0 || cells_per_side == 0 || dot_bgra[3] == 0 {
        return bgra;
    }
    let cell_texels = tile_dev_px as f32 / cells_per_side as f32;
    let half_pad = (r_dev + 1.0).ceil() as i32;
    let max_coord = tile_dev_px as i32 - 1;
    let base_alpha = dot_bgra[3] as f32;
    for iy in 0..cells_per_side {
        let cy = (iy as f32 + 0.5) * cell_texels;
        let y0 = (cy.floor() as i32 - half_pad).max(0);
        let y1 = (cy.ceil() as i32 + half_pad).min(max_coord);
        for ix in 0..cells_per_side {
            let cx = (ix as f32 + 0.5) * cell_texels;
            let x0 = (cx.floor() as i32 - half_pad).max(0);
            let x1 = (cx.ceil() as i32 + half_pad).min(max_coord);
            for py in y0..=y1 {
                let dy = py as f32 + 0.5 - cy;
                let row = py as usize * size_px;
                for px_i in x0..=x1 {
                    let dx = px_i as f32 + 0.5 - cx;
                    let dist = dx.hypot(dy);
                    let cov = (r_dev + 0.5 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let a = (cov * base_alpha).round() as u8;
                        let idx = (row + px_i as usize) * 4;
                        bgra[idx + 3] = bgra[idx + 3].max(a);
                    }
                }
            }
        }
    }
    bgra
}

fn color_to_bgra_bytes(color: Color) -> [u8; 4] {
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [ch(color.b), ch(color.g), ch(color.r), ch(color.a)]
}

struct PanGesture {
    active: bool,
    last: Point<Pixels>,
}

struct GridLattice {
    minor: f32,
    x0: i64,
    x1: i64,
    y0: i64,
    y1: i64,
}

/// Full-size canvas paint layer. Pointer callbacks report stage-local positions.
#[derive(IntoElement)]
pub struct CanvasStage {
    shapes: Rc<[CanvasShape]>,
    backdrop_split: Option<usize>,
    grid: Option<CanvasGrid>,
    crosshair: bool,
    reported_size: Size<Pixels>,
    track_bounds: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    on_pointer_down: Option<PointerCallback>,
    on_pointer_move: Option<PointerCallback>,
    on_pointer_up: Option<PointerCallback>,
    on_scroll: Option<ScrollCallback>,
    on_pan_start: Option<PanStartCallback>,
    on_pan: Option<PanCallback>,
    on_pan_end: Option<PanEndCallback>,
    on_resize: Option<ResizeCallback>,
    on_files_dropped: Option<FilesCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl CanvasStage {
    pub fn new(shapes: Vec<CanvasShape>) -> Self {
        Self::from_shared(Rc::from(shapes))
    }

    pub(crate) fn from_shared(shapes: Rc<[CanvasShape]>) -> Self {
        Self {
            shapes,
            backdrop_split: None,
            grid: None,
            crosshair: false,
            reported_size: Size {
                width: px(0.0),
                height: px(0.0),
            },
            track_bounds: None,
            on_pointer_down: None,
            on_pointer_move: None,
            on_pointer_up: None,
            on_scroll: None,
            on_pan_start: None,
            on_pan: None,
            on_pan_end: None,
            on_resize: None,
            on_files_dropped: None,
            theme: None,
            density: None,
        }
    }

    pub fn grid(mut self, grid: Option<CanvasGrid>) -> Self {
        self.grid = grid;
        self
    }

    /// Paints a Settings-style `theme.backdrop()` scrim after `split` shapes so
    /// background shapes (`..split`) are dimmed and non-interactive while shapes
    /// at `split..` paint above the backdrop.
    pub fn backdrop_split(mut self, split: Option<usize>) -> Self {
        self.backdrop_split = split;
        self
    }

    pub fn crosshair(mut self, crosshair: bool) -> Self {
        self.crosshair = crosshair;
        self
    }

    /// Shares the stage bounds so overlays can convert window points into stage space.
    pub fn track_bounds(mut self, bounds: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        self.track_bounds = Some(bounds);
        self
    }

    /// Last size the parent stored. The resize callback runs only when layout differs.
    pub fn reported_size(mut self, size: Size<Pixels>) -> Self {
        self.reported_size = size;
        self
    }

    pub fn on_pointer_down(
        mut self,
        cb: impl Fn(CanvasPointer, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pointer_down = Some(Rc::new(cb));
        self
    }

    pub fn on_pointer_move(
        mut self,
        cb: impl Fn(CanvasPointer, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pointer_move = Some(Rc::new(cb));
        self
    }

    pub fn on_pointer_up(
        mut self,
        cb: impl Fn(CanvasPointer, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pointer_up = Some(Rc::new(cb));
        self
    }

    /// Wheel over the stage. `cursor` is stage-local. Positive `delta` zooms in.
    pub fn on_scroll(
        mut self,
        cb: impl Fn(Point<Pixels>, f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_scroll = Some(Rc::new(cb));
        self
    }

    /// Middle-button press on the stage. `cursor` is stage-local.
    pub fn on_pan_start(
        mut self,
        cb: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pan_start = Some(Rc::new(cb));
        self
    }

    /// Middle-button drag. `delta` is the screen-pixel movement since the last event.
    pub fn on_pan(mut self, cb: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_pan = Some(Rc::new(cb));
        self
    }

    /// Middle-button release on or outside the stage.
    pub fn on_pan_end(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_pan_end = Some(Rc::new(cb));
        self
    }

    pub fn on_resize(mut self, cb: impl Fn(Size<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_resize = Some(Rc::new(cb));
        self
    }

    /// OS file drop. The point is stage-local, under the cursor at drop time.
    pub fn on_files_dropped(
        mut self,
        cb: impl Fn(Point<Pixels>, Vec<PathBuf>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_files_dropped = Some(Rc::new(cb));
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
}

pub(crate) fn pointer_at(
    bounds: Bounds<Pixels>,
    position: Point<Pixels>,
    modifiers: gpui::Modifiers,
    click_count: usize,
    button: PointerButton,
    shapes: &[CanvasShape],
) -> CanvasPointer {
    let local = point(position.x - bounds.origin.x, position.y - bounds.origin.y);
    let hit = hit_test_shapes(local.x.as_f32(), local.y.as_f32(), shapes);
    CanvasPointer {
        position: local,
        hit,
        shift: modifiers.shift,
        alt: modifiers.alt,
        click_count,
        button,
    }
}

fn axis_index(value: f32) -> i64 {
    if !value.is_finite() {
        return 0;
    }
    value.clamp(-1_000_000.0, 1_000_000.0) as i64
}

fn axis_range(origin: f32, step: f32, length: f32) -> (i64, i64) {
    (
        axis_index(((-origin) / step).ceil()),
        axis_index(((length - origin) / step).floor()),
    )
}

fn axis_count(origin: f32, step: f32, length: f32) -> u128 {
    let (start, end) = axis_range(origin, step, length);
    if end < start {
        0
    } else {
        (end as i128 - start as i128 + 1) as u128
    }
}

/// Minor/major lattice anchored on `grid.origin` (screen position of world zero).
/// `grid.step` is the screen size of one base cell. The minor step doubles until
/// lines stay at least [`MINOR_SCREEN_MIN`] apart and under the stroke budget.
fn grid_lattice(grid: CanvasGrid, stage: Size<Pixels>) -> Option<GridLattice> {
    let base = grid.step.as_f32();
    let width = stage.width.as_f32();
    let height = stage.height.as_f32();
    if !base.is_finite() || base <= 0.0 || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let ox = grid.origin.x.as_f32();
    let oy = grid.origin.y.as_f32();
    let mut minor = base;
    while minor < MINOR_SCREEN_MIN {
        minor *= 2.0;
    }
    loop {
        let major = minor * MAJOR_EVERY as f32;
        let strokes = axis_count(ox, minor, width)
            .saturating_add(axis_count(oy, minor, height))
            .saturating_add(axis_count(ox, major, width))
            .saturating_add(axis_count(oy, major, height));
        if strokes <= MAX_GRID_STROKES || minor >= 2_097_152.0 {
            break;
        }
        minor *= 2.0;
    }
    let (x0, x1) = axis_range(ox, minor, width);
    let (y0, y1) = axis_range(oy, minor, height);
    Some(GridLattice {
        minor,
        x0,
        x1,
        y0,
        y1,
    })
}

fn paint_hairline(window: &mut Window, origin: Point<Pixels>, line: Size<Pixels>, color: Color) {
    window.paint_quad(fill(Bounds { origin, size: line }, to_hsla(color)));
}

fn paint_grid(
    bounds: Bounds<Pixels>,
    grid: CanvasGrid,
    color: Color,
    bg: Color,
    dot_cache: &RefCell<DotGridTileCache>,
    window: &mut Window,
) {
    let Some(lattice) = grid_lattice(grid, bounds.size) else {
        dot_cache.borrow_mut().clear(window);
        return;
    };
    let ox = grid.origin.x.as_f32();
    let oy = grid.origin.y.as_f32();
    let left = bounds.origin.x.as_f32();
    let top = bounds.origin.y.as_f32();

    if grid.style == GridStyle::Dots {
        let dot_color = color.opacity(MAJOR_OPACITY).over(bg);
        let dot_bgra = color_to_bgra_bytes(dot_color);
        if dot_bgra[3] == 0 {
            dot_cache.borrow_mut().clear(window);
            return;
        }
        let cols = (lattice.x1 - lattice.x0 + 1).max(0) as u128;
        let rows = (lattice.y1 - lattice.y0 + 1).max(0) as u128;
        let total_dots = cols.saturating_mul(rows);
        let scale = window.scale_factor().max(0.5);

        if total_dots > DOT_DIRECT_THRESHOLD
            && let Some((cells_per_side, tile_dev_px)) = dot_tile_params(lattice.minor, scale)
        {
            let r_dev = DOT_RADIUS_PX * scale;
            let key = DotTileKey {
                tile_dev_px,
                cells_per_side,
                radius_dev_q16: (r_dev * 65536.0).round() as u32,
                dot_bgra,
            };
            if let Some(image) = dot_cache.borrow_mut().get_or_bake(key, r_dev, window) {
                let k = cells_per_side as i64;
                let tx0 = (lattice.x0 - 1).div_euclid(k);
                let tx1 = (lattice.x1 + 1).div_euclid(k);
                let ty0 = (lattice.y0 - 1).div_euclid(k);
                let ty1 = (lattice.y1 + 1).div_euclid(k);
                let tile_logical = cells_per_side as f32 * lattice.minor;
                let half_minor = lattice.minor * 0.5;
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for ty in ty0..=ty1 {
                        let y = top + oy + (ty * k) as f32 * lattice.minor - half_minor;
                        for tx in tx0..=tx1 {
                            let x = left + ox + (tx * k) as f32 * lattice.minor - half_minor;
                            let tile_bounds = Bounds {
                                origin: point(px(x), px(y)),
                                size: size(px(tile_logical), px(tile_logical)),
                            };
                            let _ = window.paint_image(
                                tile_bounds,
                                tile_bounds,
                                Corners::default(),
                                image.clone(),
                                0,
                                false,
                            );
                        }
                    }
                });
                return;
            }
        }

        dot_cache.borrow_mut().clear(window);
        let r = DOT_RADIUS_PX;
        let d = r * 2.0;
        let min_x = left - r - 1.0;
        let max_x = left + bounds.size.width.as_f32() + r + 1.0;
        let min_y = top - r - 1.0;
        let max_y = top + bounds.size.height.as_f32() + r + 1.0;
        let hsla = to_hsla(dot_color);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for iy in (lattice.y0 - 1)..=(lattice.y1 + 1) {
                let cy = top + oy + iy as f32 * lattice.minor;
                if cy < min_y || cy > max_y {
                    continue;
                }
                for ix in (lattice.x0 - 1)..=(lattice.x1 + 1) {
                    let cx = left + ox + ix as f32 * lattice.minor;
                    if cx < min_x || cx > max_x {
                        continue;
                    }
                    window.paint_quad(quad(
                        Bounds {
                            origin: point(px(cx - r), px(cy - r)),
                            size: size(px(d), px(d)),
                        },
                        px(r),
                        hsla,
                        Edges::default(),
                        transparent_black(),
                        BorderStyle::default(),
                    ));
                }
            }
        });
        return;
    }

    dot_cache.borrow_mut().clear(window);
    let minor_color = color.opacity(MINOR_OPACITY).over(bg);
    let major_color = color.opacity(MAJOR_OPACITY).over(bg);

    for index in lattice.x0..=lattice.x1 {
        let x = px((left + ox + index as f32 * lattice.minor).round());
        let line = if index.rem_euclid(MAJOR_EVERY) == 0 {
            major_color
        } else {
            minor_color
        };
        paint_hairline(
            window,
            point(x, bounds.origin.y),
            size(px(1.0), bounds.size.height),
            line,
        );
    }
    for index in lattice.y0..=lattice.y1 {
        let y = px((top + oy + index as f32 * lattice.minor).round());
        let line = if index.rem_euclid(MAJOR_EVERY) == 0 {
            major_color
        } else {
            minor_color
        };
        paint_hairline(
            window,
            point(bounds.origin.x, y),
            size(bounds.size.width, px(1.0)),
            line,
        );
    }
}

fn image_paint_bounds(stage: Bounds<Pixels>, shape: &CanvasShape) -> Bounds<Pixels> {
    if shape.rotation_degrees.abs() < 0.05 {
        return Bounds {
            origin: point(
                stage.origin.x + shape.origin.x,
                stage.origin.y + shape.origin.y,
            ),
            size: shape.size,
        };
    }
    let corners = shape_corners(shape);
    let mut min_x = corners[0].x.as_f32();
    let mut min_y = corners[0].y.as_f32();
    let mut max_x = min_x;
    let mut max_y = min_y;
    for corner in corners.iter().skip(1) {
        let x = corner.x.as_f32();
        let y = corner.y.as_f32();
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    Bounds {
        origin: point(stage.origin.x + px(min_x), stage.origin.y + px(min_y)),
        size: size(px((max_x - min_x).max(1.0)), px((max_y - min_y).max(1.0))),
    }
}

fn wheel_delta(delta: ScrollDelta, shift: bool) -> f32 {
    match delta {
        ScrollDelta::Pixels(pixels) => {
            if shift && pixels.x.abs() >= px(0.01) {
                pixels.x.as_f32()
            } else if pixels.y.abs() >= px(0.01) {
                pixels.y.as_f32()
            } else {
                pixels.x.as_f32()
            }
        }
        ScrollDelta::Lines(lines) => {
            if shift && lines.x.abs() >= 0.01 {
                lines.x * 20.0
            } else if lines.y.abs() >= 0.01 {
                lines.y * 20.0
            } else {
                lines.x * 20.0
            }
        }
    }
}

impl RenderOnce for CanvasStage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let bg_color = theme.canvas.bg;
        let bg = to_hsla(bg_color);
        let grid_color = theme.canvas.grid;
        let backdrop_color = to_hsla(theme.backdrop());
        let card_shadow =
            (theme.panel_shadow_opacity > 0.0).then(|| theme.shadow(Elevation::Floating));
        let shapes = self.shapes;
        let split = self.backdrop_split.map(|s| s.min(shapes.len()));
        let grid = self.grid;
        let bounds_cell = Rc::new(Cell::new(None));
        let paint_shapes = shapes.clone();
        let reported = self.reported_size;
        let on_resize = self.on_resize.clone();
        let pan_gesture = window.use_state(cx, |_, _| PanGesture {
            active: false,
            last: point(px(0.0), px(0.0)),
        });
        let dot_cache = window
            .use_keyed_state("canvas-dot-grid-tile-cache", cx, |_, _| {
                Rc::new(RefCell::new(DotGridTileCache::default()))
            })
            .read(cx)
            .clone();
        let panning = pan_gesture.read(cx).active;

        let has_split_layers = paint_shapes.iter().any(|s| {
            s.document.is_some()
                || s.todo.is_some()
                || s.color_palette.is_some()
                || s.scheduled_tasks.is_some()
                || s.copy_files.is_some()
                || s.ascii_artboard.is_some()
                || (s.image.is_some() && s.opacity < 0.999)
        });

        let mut stage = div()
            .id("canvas-stage")
            .size_full()
            .overflow_hidden()
            .when(panning, |d| d.cursor(CursorStyle::ClosedHand))
            .when(!panning && self.crosshair, |d| {
                d.cursor(CursorStyle::Crosshair)
            });

        if !has_split_layers {
            stage = stage.child(
                canvas(
                    {
                        let bounds_cell = bounds_cell.clone();
                        let track_bounds = self.track_bounds.clone();
                        move |bounds, _, _| {
                            bounds_cell.set(Some(bounds));
                            if let Some(track) = &track_bounds {
                                track.set(Some(bounds));
                            }
                            bounds
                        }
                    },
                    move |bounds, _, window, cx| {
                        if let Some(cb) = on_resize.as_ref() {
                            let dw = (bounds.size.width - reported.width).as_f32().abs();
                            let dh = (bounds.size.height - reported.height).as_f32().abs();
                            if dw > 0.5 || dh > 0.5 {
                                cb(bounds.size, window, cx);
                            }
                        }
                        window.paint_quad(quad(
                            bounds,
                            px(0.0),
                            bg,
                            Edges::default(),
                            transparent_black(),
                            BorderStyle::default(),
                        ));
                        if let Some(grid) = grid {
                            paint_grid(bounds, grid, grid_color, bg_color, &dot_cache, window);
                        } else {
                            dot_cache.borrow_mut().clear(window);
                        }
                        if let Some(split_at) = split {
                            paint_shape_batch(
                                bounds,
                                &paint_shapes[..split_at],
                                card_shadow,
                                window,
                                cx,
                            );
                            window.paint_quad(quad(
                                bounds,
                                px(0.0),
                                backdrop_color,
                                Edges::default(),
                                transparent_black(),
                                BorderStyle::default(),
                            ));
                            paint_shape_batch(
                                bounds,
                                &paint_shapes[split_at..],
                                card_shadow,
                                window,
                                cx,
                            );
                        } else {
                            paint_shape_batch(bounds, &paint_shapes, card_shadow, window, cx);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        } else {
            stage = stage.child(
                canvas(
                    {
                        let bounds_cell = bounds_cell.clone();
                        let track_bounds = self.track_bounds.clone();
                        move |bounds, _, _| {
                            bounds_cell.set(Some(bounds));
                            if let Some(track) = &track_bounds {
                                track.set(Some(bounds));
                            }
                            bounds
                        }
                    },
                    move |bounds, _, window, cx| {
                        if let Some(cb) = on_resize.as_ref() {
                            let dw = (bounds.size.width - reported.width).as_f32().abs();
                            let dh = (bounds.size.height - reported.height).as_f32().abs();
                            if dw > 0.5 || dh > 0.5 {
                                cb(bounds.size, window, cx);
                            }
                        }
                        window.paint_quad(quad(
                            bounds,
                            px(0.0),
                            bg,
                            Edges::default(),
                            transparent_black(),
                            BorderStyle::default(),
                        ));
                        if let Some(grid) = grid {
                            paint_grid(bounds, grid, grid_color, bg_color, &dot_cache, window);
                        } else {
                            dot_cache.borrow_mut().clear(window);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
            let mut run: Vec<usize> = Vec::new();
            let flush_run = |stage: gpui::Stateful<gpui::Div>, run: &mut Vec<usize>| {
                if run.is_empty() {
                    return stage;
                }
                let indices = std::mem::take(run);
                let batch_shapes = Rc::clone(&paint_shapes);
                stage.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, cx| {
                            paint_shape_indices(
                                bounds,
                                &batch_shapes,
                                &indices,
                                card_shadow,
                                window,
                                cx,
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            };
            let paint_backdrop = |stage: gpui::Stateful<gpui::Div>| {
                stage.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            window.paint_quad(quad(
                                bounds,
                                px(0.0),
                                backdrop_color,
                                Edges::default(),
                                transparent_black(),
                                BorderStyle::default(),
                            ));
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            };
            let mut backdrop_painted = false;
            for (idx, shape) in paint_shapes.iter().enumerate() {
                if split == Some(idx) && !backdrop_painted {
                    stage = flush_run(stage, &mut run);
                    stage = paint_backdrop(stage);
                    backdrop_painted = true;
                }
                if let Some(doc) = &shape.document {
                    stage = flush_run(stage, &mut run);
                    stage = stage.child(render_canvas_document(shape, doc));
                } else if let Some(todo) = &shape.todo {
                    stage = flush_run(stage, &mut run);
                    stage = stage.child(render_canvas_todo_list(shape, todo, &theme));
                } else if let Some(palette) = &shape.color_palette {
                    stage = flush_run(stage, &mut run);
                    stage = stage.child(render_canvas_color_palette(shape, palette, &theme));
                } else if let Some(scheduled) = &shape.scheduled_tasks {
                    stage = flush_run(stage, &mut run);
                    stage = stage.child(render_canvas_scheduled_tasks(shape, scheduled, &theme));
                } else if let Some(copy_files) = &shape.copy_files {
                    stage = flush_run(stage, &mut run);
                    stage = stage.child(render_canvas_copy_files(shape, copy_files, &theme));
                } else if let Some(ascii) = &shape.ascii_artboard {
                    stage = flush_run(stage, &mut run);
                    stage = stage.child(render_canvas_ascii_artboard(shape, ascii, &theme));
                } else if shape.image.is_some() && shape.opacity < 0.999 {
                    stage = flush_run(stage, &mut run);
                    stage = stage.child(render_opacity_image_shape(shape.clone(), card_shadow));
                } else {
                    run.push(idx);
                }
            }
            stage = flush_run(stage, &mut run);
            if split.is_some() && !backdrop_painted {
                stage = paint_backdrop(stage);
            }
        }

        let down = self.on_pointer_down;
        let move_cb = self.on_pointer_move;
        let up = self.on_pointer_up;
        let on_scroll = self.on_scroll;
        let on_pan_start = self.on_pan_start;
        let on_pan = self.on_pan;
        let on_pan_end = self.on_pan_end;
        let hit_start = split.unwrap_or(0);
        let shapes_down = shapes.clone();
        let shapes_move = shapes.clone();
        let shapes_up = shapes;

        if let Some(cb) = down {
            let bounds_cell = bounds_cell.clone();
            stage =
                stage.on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
                    let Some(bounds) = bounds_cell.get() else {
                        return;
                    };
                    cb(
                        pointer_at(
                            bounds,
                            ev.position,
                            ev.modifiers,
                            ev.click_count,
                            PointerButton::Primary,
                            &shapes_down[hit_start..],
                        ),
                        window,
                        cx,
                    );
                });
        }
        if let Some(cb) = move_cb {
            let bounds_cell = bounds_cell.clone();
            stage = stage.on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
                let Some(bounds) = bounds_cell.get() else {
                    return;
                };
                cb(
                    pointer_at(
                        bounds,
                        ev.position,
                        ev.modifiers,
                        1,
                        PointerButton::Primary,
                        &shapes_move[hit_start..],
                    ),
                    window,
                    cx,
                );
            });
        }
        if let Some(cb) = up {
            let bounds_cell = bounds_cell.clone();
            stage = stage.on_mouse_up(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
                let Some(bounds) = bounds_cell.get() else {
                    return;
                };
                cb(
                    pointer_at(
                        bounds,
                        ev.position,
                        ev.modifiers,
                        1,
                        PointerButton::Primary,
                        &shapes_up[hit_start..],
                    ),
                    window,
                    cx,
                );
            });
        }
        if let Some(cb) = on_scroll {
            let bounds_cell = bounds_cell.clone();
            stage = stage.on_scroll(move |ev: &ScrollEvent, window, cx| {
                let Some(bounds) = bounds_cell.get() else {
                    return;
                };
                let delta = wheel_delta(ev.delta, ev.modifiers.shift);
                if delta.abs() < 0.01 {
                    return;
                }
                cx.stop_propagation();
                let local = point(
                    ev.position.x - bounds.origin.x,
                    ev.position.y - bounds.origin.y,
                );
                cb(local, delta, window, cx);
            });
        }
        if let Some(cb) = self.on_files_dropped {
            let bounds_cell = bounds_cell.clone();
            let drop_border = to_hsla(theme.accent);
            let drop_bg = to_hsla(theme.accent.with_alpha(0.06));
            stage = stage
                .drag_over(move |style, _paths: &ExternalPaths, _window, _cx| {
                    style.border_2().border_color(drop_border).bg(drop_bg)
                })
                .on_drop(move |paths: &ExternalPaths, window, cx| {
                    let Some(bounds) = bounds_cell.get() else {
                        return;
                    };
                    let cursor = window.mouse_position();
                    cb(
                        point(cursor.x - bounds.origin.x, cursor.y - bounds.origin.y),
                        paths.paths().to_vec(),
                        window,
                        cx,
                    );
                });
        }
        if on_pan.is_some() || on_pan_start.is_some() || on_pan_end.is_some() {
            let gesture = pan_gesture.clone();
            let bounds_cell_pan = bounds_cell.clone();
            stage = stage.on_mouse_down(MouseButton::Middle, {
                let gesture = gesture.clone();
                let on_pan_start = on_pan_start.clone();
                move |ev: &MouseDownEvent, window, cx| {
                    gesture.update(cx, |state, cx| {
                        state.active = true;
                        state.last = ev.position;
                        cx.notify();
                    });
                    if let Some(cb) = &on_pan_start
                        && let Some(bounds) = bounds_cell_pan.get()
                    {
                        let local = point(
                            ev.position.x - bounds.origin.x,
                            ev.position.y - bounds.origin.y,
                        );
                        cb(local, window, cx);
                    }
                    cx.stop_propagation();
                }
            });
            if let Some(cb) = on_pan {
                stage = stage.on_mouse_move({
                    let gesture = gesture.clone();
                    move |ev: &MouseMoveEvent, window, cx| {
                        if ev.pressed_button != Some(MouseButton::Middle) {
                            return;
                        }
                        let delta = gesture.update(cx, |state, cx| {
                            if !state.active {
                                state.active = true;
                                state.last = ev.position;
                                cx.notify();
                                return point(px(0.0), px(0.0));
                            }
                            let delta =
                                point(ev.position.x - state.last.x, ev.position.y - state.last.y);
                            state.last = ev.position;
                            delta
                        });
                        if delta.x == px(0.0) && delta.y == px(0.0) {
                            return;
                        }
                        cx.stop_propagation();
                        cb(delta, window, cx);
                    }
                });
            }
            let gesture_up = gesture.clone();
            let on_pan_end_up = on_pan_end.clone();
            stage = stage.on_mouse_up(MouseButton::Middle, move |_, window, cx| {
                let was_active = gesture_up.update(cx, |state, cx| {
                    let active = state.active;
                    if active {
                        state.active = false;
                        cx.notify();
                    }
                    active
                });
                if was_active && let Some(cb) = &on_pan_end_up {
                    cb(window, cx);
                }
            });
            stage = stage.on_mouse_up_out(MouseButton::Middle, move |_, window, cx| {
                let was_active = gesture.update(cx, |state, cx| {
                    let active = state.active;
                    if active {
                        state.active = false;
                        cx.notify();
                    }
                    active
                });
                if was_active && let Some(cb) = &on_pan_end {
                    cb(window, cx);
                }
            });
        }

        stage
    }
}

/// Paints an image shape under a GPUI `.opacity(...)` wrapper so `paint_image`
/// inherits `element_opacity` (there is no public per-sprite opacity API).
fn render_opacity_image_shape(
    mut shape: CanvasShape,
    card_shadow: Option<ShadowSpec>,
) -> impl IntoElement {
    let opacity = shape.opacity.clamp(0.0, 1.0);
    shape.opacity = 1.0;
    div().absolute().inset_0().opacity(opacity).child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                paint_shape_batch(
                    bounds,
                    std::slice::from_ref(&shape),
                    card_shadow,
                    window,
                    cx,
                );
            },
        )
        .absolute()
        .inset_0(),
    )
}

fn paint_shape_indices(
    bounds: Bounds<Pixels>,
    shapes: &[CanvasShape],
    indices: &[usize],
    card_shadow: Option<ShadowSpec>,
    window: &mut Window,
    cx: &mut App,
) {
    for &idx in indices {
        if let Some(shape) = shapes.get(idx) {
            crate::canvas_clip_mask::paint_shape_with_clip_masks(
                bounds,
                shape,
                window,
                cx,
                |b, s, window, cx| {
                    paint_canvas_shape(b, s, card_shadow, window, cx);
                },
            );
        }
    }
}

fn paint_shape_batch(
    bounds: Bounds<Pixels>,
    shapes: &[CanvasShape],
    card_shadow: Option<ShadowSpec>,
    window: &mut Window,
    cx: &mut App,
) {
    crate::canvas_clip_mask::paint_shapes_with_clip_masks(
        bounds,
        shapes,
        window,
        cx,
        |b, shape, window, cx| {
            paint_canvas_shape(b, shape, card_shadow, window, cx);
        },
    );
}

fn paint_canvas_shape(
    bounds: Bounds<Pixels>,
    shape: &CanvasShape,
    card_shadow: Option<ShadowSpec>,
    window: &mut Window,
    cx: &mut App,
) {
    let empty_box = shape.size.width <= px(0.0) || shape.size.height <= px(0.0);
    if empty_box
        && shape.outline.is_none()
        && shape.strokes.is_empty()
        && shape.line.is_none()
        && shape.flow.is_none()
    {
        return;
    }
    if let Some(flow) = &shape.flow {
        paint_flow(bounds, flow, window, cx);
        return;
    }
    if let Some(line) = &shape.line {
        paint_line(bounds, line, window);
        return;
    }
    if !shape.strokes.is_empty() {
        paint_strokes(bounds, &shape.strokes, window);
        return;
    }
    if let Some(comic) = &shape.comic_grid {
        paint_canvas_comic_grid(bounds, comic, window);
        return;
    }
    if let Some(image) = &shape.image {
        if shape.opacity <= 0.001 {
            return;
        }
        let img_bounds = image_paint_bounds(bounds, shape);
        crate::clamped_image::paint_clamped_image_frame(
            window,
            img_bounds,
            Corners::all(px(0.0)),
            Arc::clone(image),
            shape.image_frame_index,
            shape.image_edge_pad,
        );
        return;
    }
    paint_shape_box(bounds, shape, card_shadow, window);
    if let Some(loading) = shape.loading {
        paint_image_loading_bar(bounds, shape, loading, window);
    }
    if let Some(label) = &shape.label {
        paint_label(bounds, shape, label, window, cx);
    }
}

fn paint_image_loading_bar(
    stage: Bounds<Pixels>,
    shape: &CanvasShape,
    loading: CanvasImageLoading,
    window: &mut Window,
) {
    let w = shape.size.width.as_f32();
    let h = shape.size.height.as_f32();
    if w < 28.0 || h < 16.0 {
        return;
    }
    let bar_w = (w * 0.56).clamp(20.0, 120.0).min((w - 8.0).max(8.0));
    let bar_h = 4.0_f32;
    let bar_x = stage.origin.x + shape.origin.x + px((w - bar_w) * 0.5);
    let bar_y = stage.origin.y + shape.origin.y + px((h - bar_h) * 0.5);
    let radius = px(bar_h * 0.5);

    window.paint_quad(quad(
        Bounds {
            origin: point(bar_x, bar_y),
            size: size(px(bar_w), px(bar_h)),
        },
        radius,
        to_hsla(loading.track_color),
        Edges::default(),
        transparent_black(),
        BorderStyle::default(),
    ));

    let (fill_x, fill_w) = if let Some(progress) = loading.progress {
        let p = if progress.is_finite() {
            progress.clamp(0.08, 1.0)
        } else {
            0.08
        };
        (bar_x, (bar_w * p).min(bar_w))
    } else {
        let seg_w = (bar_w * 0.36).max(8.0).min(bar_w);
        let t = if loading.phase.is_finite() {
            loading.phase.rem_euclid(1.0)
        } else {
            0.0
        };
        let ping_pong = 1.0 - (2.0 * t - 1.0).abs();
        (bar_x + px((bar_w - seg_w) * ping_pong), seg_w)
    };

    window.paint_quad(quad(
        Bounds {
            origin: point(fill_x, bar_y),
            size: size(px(fill_w), px(bar_h)),
        },
        radius,
        to_hsla(loading.fill_color),
        Edges::default(),
        transparent_black(),
        BorderStyle::default(),
    ));
}

fn shape_bounds(stage: Bounds<Pixels>, shape: &CanvasShape) -> Bounds<Pixels> {
    Bounds {
        origin: point(
            stage.origin.x + shape.origin.x,
            stage.origin.y + shape.origin.y,
        ),
        size: shape.size,
    }
}

fn paint_shape_box(
    stage: Bounds<Pixels>,
    shape: &CanvasShape,
    card_shadow: Option<ShadowSpec>,
    window: &mut Window,
) {
    if let Some(outline) = &shape.outline {
        paint_outline(stage, shape, outline, window);
        return;
    }
    let fill = to_hsla(shape.fill);
    let stroke = to_hsla(shape.stroke);
    let stroke_width = shape.stroke_width.max(px(0.0));
    let draw_stroke = stroke_width > px(0.0) && shape.stroke.a > 0.001;
    let border = if draw_stroke {
        stroke
    } else {
        transparent_black()
    };
    let border_width = if draw_stroke {
        Edges::all(stroke_width)
    } else {
        Edges::default()
    };
    let border_style = if shape.stroke_dashed {
        BorderStyle::Dashed
    } else {
        BorderStyle::Solid
    };
    if shape.rotation_degrees.abs() < 0.05 {
        let bounds = shape_bounds(stage, shape);
        if shape.shadow
            && let Some(spec) = card_shadow
        {
            let mut shadow = shadow_from_spec(spec);
            shadow.spread_radius = px(-6.0);
            window.paint_drop_shadows(bounds, Corners::all(shape.corner_radius), &[shadow]);
        }
        window.paint_quad(quad(
            bounds,
            shape.corner_radius,
            fill,
            border_width,
            border,
            border_style,
        ));
        return;
    }
    let corners = shape_corners(shape);
    let mut path = PathBuilder::fill();
    path.move_to(point(
        stage.origin.x + corners[0].x,
        stage.origin.y + corners[0].y,
    ));
    for corner in corners.iter().skip(1) {
        path.line_to(point(stage.origin.x + corner.x, stage.origin.y + corner.y));
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, fill);
    }
    if draw_stroke {
        let mut stroke_path = PathBuilder::stroke(stroke_width);
        stroke_path.move_to(point(
            stage.origin.x + corners[0].x,
            stage.origin.y + corners[0].y,
        ));
        for corner in corners.iter().skip(1) {
            stroke_path.line_to(point(stage.origin.x + corner.x, stage.origin.y + corner.y));
        }
        stroke_path.close();
        if let Ok(path) = stroke_path.build() {
            window.paint_path(path, stroke);
        }
    }
}

fn stage_px(stage: Bounds<Pixels>, point_in_stage: Point<Pixels>) -> Point<Pixels> {
    point(
        stage.origin.x + point_in_stage.x,
        stage.origin.y + point_in_stage.y,
    )
}

fn paint_strokes(stage: Bounds<Pixels>, strokes: &[CanvasStroke], window: &mut Window) {
    for stroke in strokes {
        if stroke.points.is_empty() || stroke.width <= px(0.0) || stroke.color.a <= 0.001 {
            continue;
        }
        let mut builder = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
            line_width: stroke.width.as_f32(),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        }));
        if stroke.dashed {
            let dash = if stroke.dash_length > px(0.0) {
                stroke.dash_length
            } else {
                px(6.0)
            };
            let gap = if stroke.dash_gap > px(0.0) {
                stroke.dash_gap
            } else {
                px(6.0)
            };
            builder = builder.dash_array(&[dash.max(px(1.0)), gap.max(px(1.0))]);
        }
        let first = stage_px(stage, stroke.points[0]);
        builder.move_to(first);
        if stroke.points.len() == 1 {
            builder.line_to(point(first.x + px(0.01), first.y));
        } else {
            let mut moved = false;
            for pt in stroke.points.iter().skip(1) {
                let p = stage_px(stage, *pt);
                if (p.x - first.x).as_f32().hypot((p.y - first.y).as_f32()) > 1e-3 {
                    moved = true;
                }
                builder.line_to(p);
            }
            if !moved {
                builder.line_to(point(first.x + px(0.01), first.y));
            }
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, to_hsla(stroke.color));
        }
    }
}

fn cubic_at(
    t: f32,
    p0: Point<Pixels>,
    p1: Point<Pixels>,
    p2: Point<Pixels>,
    p3: Point<Pixels>,
) -> (f32, f32) {
    let u = 1.0 - t;
    let (b0, b1, b2, b3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    let x = |p: Point<Pixels>| p.x.as_f32();
    let y = |p: Point<Pixels>| p.y.as_f32();
    (
        b0 * x(p0) + b1 * x(p1) + b2 * x(p2) + b3 * x(p3),
        b0 * y(p0) + b1 * y(p1) + b2 * y(p2) + b3 * y(p3),
    )
}

fn hit_test_flow(x: f32, y: f32, flow: &CanvasFlow) -> bool {
    const STEPS: usize = 64;
    let mut best = f32::MAX;
    let mut prev = cubic_at(0.0, flow.p0, flow.p1, flow.p2, flow.p3);
    for step in 1..=STEPS {
        let next = cubic_at(step as f32 / STEPS as f32, flow.p0, flow.p1, flow.p2, flow.p3);
        let (dx, dy) = (next.0 - prev.0, next.1 - prev.1);
        let len_sq = dx * dx + dy * dy;
        let t = if len_sq <= 1e-6 {
            0.0
        } else {
            (((x - prev.0) * dx + (y - prev.1) * dy) / len_sq).clamp(0.0, 1.0)
        };
        best = best.min((x - (prev.0 + dx * t)).hypot(y - (prev.1 + dy * t)));
        prev = next;
    }
    best <= flow.width.as_f32() * 0.5 + 4.0
}

fn paint_flow(stage: Bounds<Pixels>, flow: &CanvasFlow, window: &mut Window, cx: &mut App) {
    if flow.width <= px(0.0) || flow.color.a <= 0.001 {
        return;
    }
    let color = to_hsla(flow.color);
    let p0 = stage_px(stage, flow.p0);
    let p1 = stage_px(stage, flow.p1);
    let p2 = stage_px(stage, flow.p2);
    let p3 = stage_px(stage, flow.p3);
    let mut builder = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: flow.width.as_f32(),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    }));
    if flow.dashed {
        let dash = if flow.dash_length > px(0.0) {
            flow.dash_length
        } else {
            px(6.0)
        };
        let gap = if flow.dash_gap > px(0.0) {
            flow.dash_gap
        } else {
            px(6.0)
        };
        builder = builder.dash_array(&[dash.max(px(1.0)), gap.max(px(1.0))]);
    }
    builder.move_to(p0);
    let (end, c1, c2) = cubic_bezier_args(p3, p1, p2);
    builder.cubic_bezier_to(end, c1, c2);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
    let mut arrow = |from: Point<Pixels>, to: Point<Pixels>| {
        let dx = (to.x - from.x).as_f32();
        let dy = (to.y - from.y).as_f32();
        let len = dx.hypot(dy);
        if len <= 0.01 {
            return;
        }
        let half_len = (flow.width.as_f32() * flow.arrow_size_ratio * 0.5).max(0.0);
        if half_len <= 0.0 {
            return;
        }
        let local = point(to.x - stage.origin.x, to.y - stage.origin.y);
        let tri = arrow_triangle(
            local,
            dx / len,
            dy / len,
            half_len,
            half_len * 2.0 / 3.0_f32.sqrt(),
        )
        .map(|p| stage_px(stage, p));
        let mut path = PathBuilder::fill();
        path.move_to(tri[0]);
        path.line_to(tri[1]);
        path.line_to(tri[2]);
        path.close();
        if let Ok(built) = path.build() {
            window.paint_path(built, color);
        }
    };
    if flow.arrow_start {
        arrow(p1, p0);
    }
    if flow.arrow_end {
        arrow(p2, p3);
    }
    if let Some(label) = &flow.label {
        paint_flow_label(stage, flow, label, window, cx);
    }
}

fn paint_flow_label(
    stage: Bounds<Pixels>,
    flow: &CanvasFlow,
    label: &SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let (theme, _) = resolve_theme(cx, None, None);
    let (mx, my) = cubic_at(0.5, flow.p0, flow.p1, flow.p2, flow.p3);
    let font_size = px(11.0);
    let runs = [TextRun {
        len: label.len(),
        font: Font {
            family: gpui_duckx_theme::UI_FONT_FAMILY.into(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: FontWeight::MEDIUM,
            style: FontStyle::Normal,
        },
        color: to_hsla(theme.text.primary),
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let Ok(lines) = window
        .text_system()
        .shape_text(label.clone(), font_size, &runs, None, None)
    else {
        return;
    };
    let text_w = lines
        .iter()
        .map(|line| line.size(px(14.0)).width)
        .fold(px(0.0), |a, b| a.max(b));
    let pad = px(6.0);
    let w = text_w + pad * 2.0;
    let h = px(18.0);
    let origin = stage_px(stage, point(px(mx) - w * 0.5, px(my) - h * 0.5));
    let bounds = Bounds {
        origin,
        size: size(w, h),
    };
    window.paint_quad(quad(
        bounds,
        px(6.0),
        to_hsla(theme.toolbar_bg),
        Edges::all(px(1.0)),
        to_hsla(theme.border),
        BorderStyle::Solid,
    ));
    let _ = cx;
    let mut y = origin.y + px(3.0);
    for line in &lines {
        let _ = line.paint(
            point(origin.x + pad, y),
            px(14.0),
            TextAlign::Left,
            None,
            window,
            cx,
        );
        y += px(14.0);
    }
}

fn paint_line(stage: Bounds<Pixels>, line: &CanvasLine, window: &mut Window) {
    if line.width <= px(0.0) || line.color.a <= 0.001 {
        return;
    }
    let color = to_hsla(line.color);
    let start = stage_px(stage, line.start);
    let end = stage_px(stage, line.end);
    let mut builder = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: line.width.as_f32(),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    }));
    if line.dashed {
        let dash = if line.dash_length > px(0.0) {
            line.dash_length
        } else {
            px(6.0)
        };
        let gap = if line.dash_gap > px(0.0) {
            line.dash_gap
        } else {
            px(6.0)
        };
        builder = builder.dash_array(&[dash.max(px(1.0)), gap.max(px(1.0))]);
    }
    builder.move_to(start);
    if (end.x - start.x).as_f32().hypot((end.y - start.y).as_f32()) <= 1e-3 {
        builder.line_to(point(start.x + px(0.01), start.y));
    } else {
        builder.line_to(end);
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }

    if (line.arrow_start || line.arrow_end)
        && let Some((ux, uy, half_len, half_w)) = line_arrow_geometry(line)
        && half_len > 0.0
    {
        let mut paint_tri = |tri: [Point<Pixels>; 3]| {
            let mut arrow = PathBuilder::fill();
            arrow.move_to(tri[0]);
            arrow.line_to(tri[1]);
            arrow.line_to(tri[2]);
            arrow.close();
            if let Ok(path) = arrow.build() {
                window.paint_path(path, color);
            }
        };
        if line.arrow_start {
            paint_tri(arrow_triangle(start, -ux, -uy, half_len, half_w));
        }
        if line.arrow_end {
            paint_tri(arrow_triangle(end, ux, uy, half_len, half_w));
        }
    }
}

fn paint_filled_outline(
    stage: Bounds<Pixels>,
    outline: &CanvasOutline,
    color: gpui::Hsla,
    window: &mut Window,
) {
    let fill_rule = match outline.fill_rule {
        CanvasFillRule::EvenOdd => GpuiFillRule::EvenOdd,
        CanvasFillRule::NonZero => GpuiFillRule::NonZero,
    };
    let mut fill_path =
        PathBuilder::default().with_style(PathStyle::Fill(FillOptions { fill_rule }));
    trace_outline(&mut fill_path, stage, outline);
    if let Ok(path) = fill_path.build() {
        window.paint_path(path, color);
    }
}

fn paint_stroked_outline(
    stage: Bounds<Pixels>,
    shape: &CanvasShape,
    outline: &CanvasOutline,
    line_width: Pixels,
    color: gpui::Hsla,
    window: &mut Window,
) {
    let cap = match outline.stroke_cap {
        CanvasStrokeCap::Butt => LineCap::Butt,
        CanvasStrokeCap::Round => LineCap::Round,
        CanvasStrokeCap::Square => LineCap::Square,
    };
    let join = match outline.stroke_join {
        CanvasStrokeJoin::Miter => LineJoin::Miter,
        CanvasStrokeJoin::Round => LineJoin::Round,
        CanvasStrokeJoin::Bevel => LineJoin::Bevel,
    };
    let mut stroke_path = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: line_width.as_f32(),
        line_cap: cap,
        line_join: join,
        miter_limit: outline.stroke_miter_limit.max(1.0),
    }));
    if shape.stroke_dashed {
        let dash = if shape.dash_length > px(0.0) {
            shape.dash_length
        } else {
            px(6.0)
        };
        let gap = if shape.dash_gap > px(0.0) {
            shape.dash_gap
        } else {
            px(4.0)
        };
        stroke_path = stroke_path.dash_array(&[dash, gap]);
    }
    trace_outline(&mut stroke_path, stage, outline);
    if let Ok(path) = stroke_path.build() {
        window.paint_path(path, color);
    }
}

fn paint_outline(
    stage: Bounds<Pixels>,
    shape: &CanvasShape,
    outline: &CanvasOutline,
    window: &mut Window,
) {
    if outline.is_empty() {
        return;
    }
    let fill = to_hsla(shape.fill);
    let stroke_color = to_hsla(shape.stroke);
    let stroke_width = shape.stroke_width.max(px(0.0));
    let draw_stroke = stroke_width > px(0.0) && shape.stroke.a > 0.001;

    // Seamless fast path: opaque closed fill over a 2x centered stroke has zero AA seam.
    if draw_stroke
        && outline.stroke_align == CanvasStrokeAlign::Outer
        && shape.fill.a >= 0.999
        && !outline.contours.is_empty()
        && outline.contours.iter().all(|c| c.closed)
    {
        paint_stroked_outline(
            stage,
            shape,
            outline,
            stroke_width * 2.0,
            stroke_color,
            window,
        );
        paint_filled_outline(stage, outline, fill, window);
        return;
    }

    if shape.fill.a > 0.001 {
        paint_filled_outline(stage, outline, fill, window);
    }
    if draw_stroke {
        if let Some(stroke_geom) = outline.stroke_geometry.as_deref() {
            if !stroke_geom.is_empty() {
                paint_filled_outline(stage, stroke_geom, stroke_color, window);
            }
        } else {
            paint_stroked_outline(stage, shape, outline, stroke_width, stroke_color, window);
        }
    }
}

pub(super) fn trace_outline(
    path: &mut PathBuilder,
    stage: Bounds<Pixels>,
    outline: &CanvasOutline,
) {
    for contour in &outline.contours {
        if contour.points.len() < 2 {
            continue;
        }
        let start = stage_px(stage, contour.points[0].anchor);
        path.move_to(start);
        let count = contour.points.len();
        let segments = if contour.closed {
            count
        } else {
            count.saturating_sub(1)
        };
        for index in 0..segments {
            let current = &contour.points[index];
            let next = &contour.points[(index + 1) % count];
            let to = stage_px(stage, next.anchor);
            if current.handle_out.is_none() && next.handle_in.is_none() {
                path.line_to(to);
            } else {
                let control_out = current.handle_out.unwrap_or(current.anchor);
                let control_in = next.handle_in.unwrap_or(next.anchor);
                // GPUI takes the end point first. Lyon takes the controls first.
                let (end, control_a, control_b) = cubic_bezier_args(
                    to,
                    stage_px(stage, control_out),
                    stage_px(stage, control_in),
                );
                path.cubic_bezier_to(end, control_a, control_b);
            }
        }
        if contour.closed {
            path.close();
        }
    }
}

/// Argument order for [`PathBuilder::cubic_bezier_to`]: end, then the two controls.
fn cubic_bezier_args(
    to: Point<Pixels>,
    control_out: Point<Pixels>,
    control_in: Point<Pixels>,
) -> (Point<Pixels>, Point<Pixels>, Point<Pixels>) {
    (to, control_out, control_in)
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn label_run(
    label: &CanvasLabel,
    len: usize,
    color: Color,
    weight: f32,
    italic: bool,
    strikethrough: bool,
) -> TextRun {
    let hsla = to_hsla(color);
    TextRun {
        len,
        font: Font {
            family: label.font_family.clone(),
            weight: FontWeight(weight),
            style: if italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            features: FontFeatures::default(),
            fallbacks: None,
        },
        color: hsla,
        background_color: None,
        underline: None,
        strikethrough: strikethrough.then_some(StrikethroughStyle {
            thickness: px(1.0).max(label.font_size * 0.06),
            color: Some(hsla),
        }),
    }
}

fn label_text_runs(label: &CanvasLabel) -> Vec<TextRun> {
    let content = label.content.as_ref();
    let len = content.len();
    if len == 0 || label.spans.is_empty() {
        return vec![label_run(
            label,
            len,
            label.color,
            label.weight,
            label.italic,
            label.strikethrough,
        )];
    }
    let clamped: Vec<(usize, usize, &CanvasTextSpan)> = label
        .spans
        .iter()
        .filter_map(|span| {
            let start = floor_char_boundary(content, span.start);
            let end = ceil_char_boundary(content, span.end).max(start);
            (start < end).then_some((start, end, span))
        })
        .collect();
    if clamped.is_empty() {
        return vec![label_run(
            label,
            len,
            label.color,
            label.weight,
            label.italic,
            label.strikethrough,
        )];
    }
    let mut cuts = Vec::with_capacity(clamped.len() * 2 + 2);
    cuts.push(0);
    cuts.push(len);
    for (start, end, _) in &clamped {
        cuts.push(*start);
        cuts.push(*end);
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut runs = Vec::with_capacity(cuts.len());
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a >= b {
            continue;
        }
        let mut color = label.color;
        let mut weight = label.weight;
        let mut italic = label.italic;
        let mut strikethrough = label.strikethrough;
        for (start, end, span) in &clamped {
            if *start <= a && b <= *end {
                if let Some(c) = span.color {
                    color = c;
                }
                if let Some(w) = span.weight {
                    weight = w;
                }
                if let Some(i) = span.italic {
                    italic = i;
                }
                if let Some(s) = span.strikethrough {
                    strikethrough = s;
                }
            }
        }
        runs.push(label_run(
            label,
            b - a,
            color,
            weight,
            italic,
            strikethrough,
        ));
    }
    runs
}

fn paint_label(
    stage: Bounds<Pixels>,
    shape: &CanvasShape,
    label: &CanvasLabel,
    window: &mut Window,
    cx: &mut App,
) {
    if label.content.is_empty() || label.font_size <= px(0.0) {
        return;
    }
    let box_bounds = shape_bounds(stage, shape);
    if let Some(vector_runs) = &label.vector_runs {
        if !vector_runs.is_empty() {
            window.with_content_mask(Some(ContentMask { bounds: box_bounds }), |window| {
                for run in vector_runs {
                    if run.outline.is_empty() || run.color.a <= 0.001 {
                        continue;
                    }
                    let fill_rule = match run.outline.fill_rule {
                        CanvasFillRule::EvenOdd => GpuiFillRule::EvenOdd,
                        CanvasFillRule::NonZero => GpuiFillRule::NonZero,
                    };
                    let mut fill_path = PathBuilder::default()
                        .with_style(PathStyle::Fill(FillOptions { fill_rule }));
                    trace_outline(&mut fill_path, stage, &run.outline);
                    if let Ok(path) = fill_path.build() {
                        window.paint_path(path, to_hsla(run.color));
                    }
                }
            });
        }
        return;
    }
    let pad_x = label.padding_x.max(px(0.0));
    let pad_y = label.padding_y.max(px(0.0));
    let wrap = (box_bounds.size.width - pad_x * 2.0).max(px(1.0));
    let runs = label_text_runs(label);
    let Ok(lines) = window.text_system().shape_text(
        label.content.clone(),
        label.font_size,
        &runs,
        Some(wrap),
        None,
    ) else {
        return;
    };
    let align = label.align.gpui();
    window.with_content_mask(Some(ContentMask { bounds: box_bounds }), |window| {
        window.paint_layer(|window| {
            let mut y = box_bounds.origin.y + pad_y;
            let x = box_bounds.origin.x + pad_x;
            for line in &lines {
                let row = Bounds {
                    origin: point(x, y),
                    size: size(wrap, label.line_height),
                };
                let _ = line.paint(row.origin, label.line_height, align, Some(row), window, cx);
                y += line.size(label.line_height).height;
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(id: &str, x: f32, y: f32, w: f32, h: f32) -> CanvasShape {
        CanvasShape {
            id: id.into(),
            origin: point(px(x), px(y)),
            size: gpui::size(px(w), px(h)),
            rotation_degrees: 0.0,
            corner_radius: px(0.0),
            fill: Color::hex(0xffffff),
            stroke: Color::TRANSPARENT,
            stroke_width: px(0.0),
            stroke_dashed: false,
            dash_length: px(0.0),
            dash_gap: px(0.0),
            image: None,
            image_frame_index: 0,
            image_edge_pad: 0,
            opacity: 1.0,
            loading: None,
            label: None,
            outline: None,
            strokes: Vec::new(),
            line: None,
            hit_mask: None,
            document: None,
            todo: None,
            color_palette: None,
            scheduled_tasks: None,
            copy_files: None,
            ascii_artboard: None,
            comic_grid: None,
            shadow: false,
            flow: None,
            clip_masks: Vec::new(),
        }
    }

    #[test]
    fn clip_masks_reject_points_outside_the_fill() {
        let mut photo = shape("photo", 0.0, 0.0, 100.0, 100.0);
        photo.clip_masks = vec![CanvasOutline::single(
            vec![
                CanvasOutlinePoint {
                    anchor: point(px(0.0), px(0.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(40.0), px(0.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(40.0), px(40.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(0.0), px(40.0)),
                    handle_in: None,
                    handle_out: None,
                },
            ],
            true,
        )];
        let shapes = vec![shape("back", 0.0, 0.0, 200.0, 200.0), photo];
        assert_eq!(
            hit_test_shapes(10.0, 10.0, &shapes).as_deref(),
            Some("photo")
        );
        assert_eq!(
            hit_test_shapes(80.0, 80.0, &shapes).as_deref(),
            Some("back")
        );
    }

    #[test]
    fn line_hit_test_matches_segment_and_arrowheads_and_skips_diagonal_aabb() {
        let mut horiz = shape("horiz", 0.0, 10.0, 100.0, 0.0);
        horiz.line = Some(CanvasLine {
            start: point(px(0.0), px(10.0)),
            end: point(px(100.0), px(10.0)),
            color: Color::hex(0x111111),
            width: px(2.0),
            dashed: false,
            dash_length: px(6.0),
            dash_gap: px(6.0),
            arrow_start: false,
            arrow_end: false,
            arrow_size_ratio: 6.0,
        });
        assert_eq!(
            hit_test_shapes(50.0, 10.0, &[horiz.clone()]).as_deref(),
            Some("horiz")
        );
        assert!(hit_test_shapes(50.0, 30.0, &[horiz]).is_none());

        let mut diag_arrow = shape("arrow", 0.0, 0.0, 100.0, 100.0);
        diag_arrow.line = Some(CanvasLine {
            start: point(px(0.0), px(0.0)),
            end: point(px(100.0), px(100.0)),
            color: Color::hex(0x111111),
            width: px(4.0),
            dashed: false,
            dash_length: px(6.0),
            dash_gap: px(6.0),
            arrow_start: false,
            arrow_end: true,
            arrow_size_ratio: 6.0,
        });
        // On diagonal shaft
        assert_eq!(
            hit_test_shapes(50.0, 50.0, &[diag_arrow.clone()]).as_deref(),
            Some("arrow")
        );
        // Inside AABB (0, 90) far from diagonal -> miss
        assert!(hit_test_shapes(0.0, 90.0, &[diag_arrow.clone()]).is_none());
        // Slightly past the end tip inside the arrowhead tip (ux=uy=1/sqrt(2), half_len=12 -> tip ~ 108.48, 108.48)
        assert_eq!(
            hit_test_shapes(106.0, 106.0, &[diag_arrow]).as_deref(),
            Some("arrow")
        );
    }

    #[test]
    fn stroke_hit_test_matches_ink_and_skips_empty_bbox_and_dash_gaps() {
        let mut draw = shape("draw", 0.0, 0.0, 100.0, 100.0);
        draw.strokes.push(CanvasStroke {
            points: vec![point(px(0.0), px(0.0)), point(px(100.0), px(0.0))],
            color: Color::hex(0x111111),
            width: px(4.0),
            dashed: false,
            dash_length: px(6.0),
            dash_gap: px(6.0),
        });
        // Directly on the stroke
        assert_eq!(
            hit_test_shapes(50.0, 2.0, &[draw.clone()]).as_deref(),
            Some("draw")
        );
        // Inside bounding box (50, 50) but far from the stroke -> miss
        assert!(hit_test_shapes(50.0, 50.0, &[draw]).is_none());

        // Dashed stroke hits on dash [0..10] and misses in gap [15..25]
        let mut dashed = shape("dashed", 0.0, 0.0, 100.0, 20.0);
        dashed.strokes.push(CanvasStroke {
            points: vec![point(px(0.0), px(0.0)), point(px(100.0), px(0.0))],
            color: Color::hex(0x111111),
            width: px(2.0),
            dashed: true,
            dash_length: px(10.0),
            dash_gap: px(20.0),
        });
        assert_eq!(
            hit_test_shapes(5.0, 0.0, &[dashed.clone()]).as_deref(),
            Some("dashed")
        );
        assert!(hit_test_shapes(20.0, 0.0, &[dashed]).is_none());

        // Single-point dot hit
        let mut dot = shape("dot", 0.0, 0.0, 10.0, 10.0);
        dot.strokes.push(CanvasStroke {
            points: vec![point(px(5.0), px(5.0))],
            color: Color::hex(0x111111),
            width: px(4.0),
            dashed: false,
            dash_length: px(6.0),
            dash_gap: px(6.0),
        });
        assert_eq!(hit_test_shapes(7.0, 5.0, &[dot]).as_deref(), Some("dot"));
    }

    #[test]
    fn front_shape_wins_the_hit_test() {
        let shapes = vec![
            shape("back", 0.0, 0.0, 40.0, 40.0),
            shape("front", 20.0, 20.0, 40.0, 40.0),
        ];
        assert_eq!(
            hit_test_shapes(10.0, 10.0, &shapes).unwrap().as_ref(),
            "back"
        );
        assert_eq!(
            hit_test_shapes(30.0, 30.0, &shapes).unwrap().as_ref(),
            "front"
        );
        assert!(hit_test_shapes(70.0, 70.0, &shapes).is_none());
    }

    #[test]
    fn grid_coarsens_until_lines_are_at_least_32px_and_keeps_world_zero() {
        let lattice = grid_lattice(
            CanvasGrid::new(px(8.0), point(px(0.0), px(0.0))),
            size(px(320.0), px(32.0)),
        )
        .unwrap();
        assert!((lattice.minor - 32.0).abs() < 0.01);
        assert_eq!(lattice.x0, 0);
        assert_eq!(lattice.x1, 10);
        assert_eq!(0_i64.rem_euclid(MAJOR_EVERY), 0);
    }

    #[test]
    fn grid_index_zero_stays_on_the_world_origin_when_the_view_is_shifted() {
        let lattice = grid_lattice(
            CanvasGrid::new(px(40.0), point(px(80.0), px(10.0))),
            size(px(200.0), px(40.0)),
        )
        .unwrap();
        assert!((lattice.minor - 40.0).abs() < 0.01);
        assert_eq!(lattice.x0, -2);
        assert!((80.0 + lattice.x0 as f32 * lattice.minor).abs() < 0.01);
    }

    #[test]
    fn dot_tile_params_stays_within_shared_atlas_and_falls_back_when_zoomed_in() {
        let (cells, tile_px) = dot_tile_params(32.0, 1.0).expect("tile at 1x");
        assert_eq!(cells, 10);
        assert_eq!(tile_px, 320);
        assert!(tile_px <= DOT_TILE_MAX_DEV_PX as u32);

        let (cells_2x, tile_px_2x) = dot_tile_params(32.0, 2.0).expect("tile at 2x");
        assert_eq!(cells_2x, 6);
        assert_eq!(tile_px_2x, 384);
        assert!(tile_px_2x <= DOT_TILE_MAX_DEV_PX as u32);

        assert!(dot_tile_params(400.0, 1.0).is_none());
        assert!(dot_tile_params(0.0, 1.0).is_none());
        assert!(dot_tile_params(f32::NAN, 1.0).is_none());
    }

    #[test]
    fn bake_dot_tile_bgra_places_opaque_dots_at_cell_centers_with_transparent_haloless_borders() {
        let dot = [0x33, 0x22, 0x11, 0xff];
        let tile = 64u32;
        let bgra = bake_dot_tile_bgra(tile, 2, 1.5, dot);
        assert_eq!(bgra.len(), (tile * tile * 4) as usize);

        let px_at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * tile + x) * 4) as usize;
            [bgra[i], bgra[i + 1], bgra[i + 2], bgra[i + 3]]
        };

        // Borders are transparent with matching RGB (no bilinear dark halo).
        assert_eq!(px_at(0, 0), [dot[0], dot[1], dot[2], 0]);
        assert_eq!(px_at(tile - 1, 0), [dot[0], dot[1], dot[2], 0]);
        assert_eq!(px_at(0, tile - 1), [dot[0], dot[1], dot[2], 0]);
        assert_eq!(px_at(tile - 1, tile - 1), [dot[0], dot[1], dot[2], 0]);

        // Cell centers (16, 16) and (48, 48) are solid dots.
        assert_eq!(px_at(16, 16)[3], 255);
        assert_eq!(px_at(48, 16)[3], 255);
        assert_eq!(px_at(16, 48)[3], 255);
        assert_eq!(px_at(48, 48)[3], 255);
        assert_eq!(px_at(32, 32)[3], 0);
    }

    #[test]
    fn cubic_bezier_args_put_the_segment_end_first() {
        let end = point(px(20.0), px(10.0));
        let control_out = point(px(8.0), px(0.0));
        let control_in = point(px(20.0), px(4.0));
        let (to, first, second) = cubic_bezier_args(end, control_out, control_in);
        assert_eq!(to, end);
        assert_eq!(first, control_out);
        assert_eq!(second, control_in);
    }

    #[test]
    fn label_text_runs_split_spans_safely_and_tint_strikethrough() {
        let base = Color::hex(0x111111);
        let red = Color::hex(0xff0000);
        let content = "hi สวัสดี!";
        let thai_start = "hi ".len();
        let thai_end = "hi สวัสดี".len();
        let label = CanvasLabel {
            content: content.into(),
            font_family: "Google Sans".into(),
            font_size: px(24.0),
            line_height: px(30.0),
            color: base,
            padding_x: px(2.0),
            padding_y: px(1.2),
            weight: 500.0,
            italic: false,
            strikethrough: false,
            align: CanvasTextAlign::Left,
            spans: vec![
                CanvasTextSpan {
                    start: thai_start,
                    end: thai_end,
                    color: Some(red),
                    weight: Some(700.0),
                    italic: Some(true),
                    strikethrough: Some(true),
                },
                CanvasTextSpan {
                    start: thai_end,
                    end: 999,
                    color: None,
                    weight: None,
                    italic: None,
                    strikethrough: None,
                },
            ],
            vector_runs: None,
        };
        let runs = label_text_runs(&label);
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), content.len());
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].color, to_hsla(base));
        assert_eq!(runs[1].color, to_hsla(red));
        assert_eq!(runs[1].font.weight, FontWeight(700.0));
        assert_eq!(runs[1].font.style, FontStyle::Italic);
        assert_eq!(
            runs[1].strikethrough.as_ref().and_then(|s| s.color),
            Some(to_hsla(red))
        );
        assert_eq!(runs[2].color, to_hsla(base));
    }

    #[test]
    fn outline_hit_test_clicks_through_concave_cutout_and_unfilled_center() {
        let back = shape("back", 0.0, 0.0, 200.0, 200.0);

        // Concave C-shaped / boomerang polygon inside [0..200, 0..200]:
        // right bay around (140, 100) is outside the polygon even though inside its AABB.
        let mut concave = shape("concave", 0.0, 0.0, 200.0, 200.0);
        concave.outline = Some(CanvasOutline::single(
            vec![
                CanvasOutlinePoint {
                    anchor: point(px(10.0), px(10.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(190.0), px(10.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(80.0), px(100.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(190.0), px(190.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(10.0), px(190.0)),
                    handle_in: None,
                    handle_out: None,
                },
            ],
            true,
        ));

        let shapes = vec![back.clone(), concave];
        // Solid left spine -> hits concave front shape
        assert_eq!(
            hit_test_shapes(40.0, 100.0, &shapes).as_deref(),
            Some("concave")
        );
        // Inside concave cutout on the right -> clicks through to back
        assert_eq!(
            hit_test_shapes(150.0, 100.0, &shapes).as_deref(),
            Some("back")
        );

        // Unfilled closed outline -> hollow interior clicks through, stroke hits
        let mut hollow = shape("hollow", 0.0, 0.0, 100.0, 100.0);
        hollow.fill = Color::TRANSPARENT;
        hollow.stroke = Color::hex(0x222222);
        hollow.stroke_width = px(2.0);
        hollow.outline = Some(CanvasOutline::single(
            vec![
                CanvasOutlinePoint {
                    anchor: point(px(0.0), px(0.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(100.0), px(0.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(100.0), px(100.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(0.0), px(100.0)),
                    handle_in: None,
                    handle_out: None,
                },
            ],
            true,
        ));
        let hollow_stack = vec![back.clone(), hollow];
        assert_eq!(
            hit_test_shapes(50.0, 50.0, &hollow_stack).as_deref(),
            Some("back")
        );
        assert_eq!(
            hit_test_shapes(50.0, 2.0, &hollow_stack).as_deref(),
            Some("hollow")
        );

        // Dashed unfilled outline -> dash hits, gap clicks through
        let mut dashed = shape("dashed-outline", 0.0, 0.0, 100.0, 100.0);
        dashed.fill = Color::TRANSPARENT;
        dashed.stroke = Color::hex(0x222222);
        dashed.stroke_width = px(2.0);
        dashed.stroke_dashed = true;
        dashed.dash_length = px(10.0);
        dashed.dash_gap = px(20.0);
        dashed.outline = Some(CanvasOutline::single(
            vec![
                CanvasOutlinePoint {
                    anchor: point(px(0.0), px(0.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(100.0), px(0.0)),
                    handle_in: None,
                    handle_out: None,
                },
            ],
            false,
        ));
        let dashed_stack = vec![back.clone(), dashed];
        assert_eq!(
            hit_test_shapes(5.0, 0.0, &dashed_stack).as_deref(),
            Some("dashed-outline")
        );
        assert_eq!(
            hit_test_shapes(20.0, 0.0, &dashed_stack).as_deref(),
            Some("back")
        );

        // Curved cubic Bezier outline -> hits inside curve belly, misses outside curve corner
        let mut curved = shape("curved", 0.0, 0.0, 100.0, 100.0);
        curved.outline = Some(CanvasOutline::single(
            vec![
                CanvasOutlinePoint {
                    anchor: point(px(0.0), px(100.0)),
                    handle_in: None,
                    handle_out: Some(point(px(0.0), px(0.0))),
                },
                CanvasOutlinePoint {
                    anchor: point(px(100.0), px(100.0)),
                    handle_in: Some(point(px(100.0), px(0.0))),
                    handle_out: None,
                },
            ],
            true,
        ));
        let curved_stack = vec![back, curved];
        assert_eq!(
            hit_test_shapes(50.0, 70.0, &curved_stack).as_deref(),
            Some("curved")
        );
        assert_eq!(
            hit_test_shapes(8.0, 8.0, &curved_stack).as_deref(),
            Some("back")
        );
    }

    #[test]
    fn labeled_dashed_text_box_keeps_interior_hit_testing() {
        let mut text = shape("text-box", 10.0, 10.0, 120.0, 60.0);
        text.fill = Color::TRANSPARENT;
        text.stroke = Color::hex(0x333333);
        text.stroke_width = px(1.0);
        text.stroke_dashed = true;
        text.label = Some(CanvasLabel {
            content: "Hello".into(),
            font_family: "Google Sans".into(),
            font_size: px(16.0),
            line_height: px(20.0),
            color: Color::hex(0x111111),
            padding_x: px(4.0),
            padding_y: px(4.0),
            weight: 500.0,
            italic: false,
            strikethrough: false,
            align: CanvasTextAlign::Left,
            spans: Vec::new(),
            vector_runs: None,
        });
        text.outline = Some(CanvasOutline::single(
            vec![
                CanvasOutlinePoint {
                    anchor: point(px(10.0), px(10.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(130.0), px(10.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(130.0), px(70.0)),
                    handle_in: None,
                    handle_out: None,
                },
                CanvasOutlinePoint {
                    anchor: point(px(10.0), px(70.0)),
                    handle_in: None,
                    handle_out: None,
                },
            ],
            true,
        ));
        assert_eq!(
            hit_test_shapes(70.0, 40.0, &[text]).as_deref(),
            Some("text-box")
        );
    }

    #[test]
    fn multi_contour_outline_clicks_through_hole_under_evenodd_and_opposite_nonzero() {
        let pt = |x: f32, y: f32| CanvasOutlinePoint {
            anchor: point(px(x), px(y)),
            handle_in: None,
            handle_out: None,
        };
        let outer = CanvasOutlineContour {
            points: vec![
                pt(0.0, 0.0),
                pt(100.0, 0.0),
                pt(100.0, 100.0),
                pt(0.0, 100.0),
            ],
            closed: true,
        };
        let inner_same = CanvasOutlineContour {
            points: vec![
                pt(25.0, 25.0),
                pt(75.0, 25.0),
                pt(75.0, 75.0),
                pt(25.0, 75.0),
            ],
            closed: true,
        };
        let inner_opp = CanvasOutlineContour {
            points: vec![
                pt(25.0, 25.0),
                pt(25.0, 75.0),
                pt(75.0, 75.0),
                pt(75.0, 25.0),
            ],
            closed: true,
        };

        let back = shape("back", 0.0, 0.0, 200.0, 200.0);

        let mut eo = shape("eo-donut", 0.0, 0.0, 100.0, 100.0);
        eo.outline = Some(CanvasOutline {
            contours: vec![outer.clone(), inner_same.clone()],
            fill_rule: CanvasFillRule::EvenOdd,
            stroke_cap: CanvasStrokeCap::Butt,
            stroke_join: CanvasStrokeJoin::Miter,
            stroke_miter_limit: 4.0,
            stroke_align: CanvasStrokeAlign::Center,
            stroke_geometry: None,
        });
        let eo_stack = vec![back.clone(), eo];
        assert_eq!(
            hit_test_shapes(10.0, 10.0, &eo_stack).as_deref(),
            Some("eo-donut")
        );
        assert_eq!(
            hit_test_shapes(50.0, 50.0, &eo_stack).as_deref(),
            Some("back")
        );

        let mut nz_same = shape("nz-same", 0.0, 0.0, 100.0, 100.0);
        nz_same.outline = Some(CanvasOutline {
            contours: vec![outer.clone(), inner_same],
            fill_rule: CanvasFillRule::NonZero,
            stroke_cap: CanvasStrokeCap::Butt,
            stroke_join: CanvasStrokeJoin::Miter,
            stroke_miter_limit: 4.0,
            stroke_align: CanvasStrokeAlign::Center,
            stroke_geometry: None,
        });
        assert_eq!(
            hit_test_shapes(50.0, 50.0, &[back.clone(), nz_same]).as_deref(),
            Some("nz-same")
        );

        let mut nz_opp = shape("nz-opp", 0.0, 0.0, 100.0, 100.0);
        nz_opp.outline = Some(CanvasOutline {
            contours: vec![outer, inner_opp],
            fill_rule: CanvasFillRule::NonZero,
            stroke_cap: CanvasStrokeCap::Butt,
            stroke_join: CanvasStrokeJoin::Miter,
            stroke_miter_limit: 4.0,
            stroke_align: CanvasStrokeAlign::Center,
            stroke_geometry: None,
        });
        assert_eq!(
            hit_test_shapes(50.0, 50.0, &[back, nz_opp]).as_deref(),
            Some("back")
        );
    }

    #[test]
    fn hit_mask_clicks_through_transparent_svg_regions_and_preserves_thin_strokes() {
        let back = shape("back", 0.0, 0.0, 200.0, 200.0);

        // 100x100 L-shaped opaque mask: left 40px and bottom 40px solid, top-right 60x60 transparent.
        let mut l_bgra = vec![0u8; 100 * 100 * 4];
        for y in 0..100usize {
            for x in 0..100usize {
                if x < 40 || y >= 60 {
                    let i = (y * 100 + x) * 4;
                    l_bgra[i + 3] = 255;
                }
            }
        }
        let l_mask = CanvasHitMask::from_bgra_alpha(100, 100, &l_bgra, 256, 8).unwrap();
        let mut svg_l = shape("svg-l", 0.0, 0.0, 100.0, 100.0);
        svg_l.fill = Color::TRANSPARENT;
        svg_l.hit_mask = Some(l_mask);

        let stack = vec![back.clone(), svg_l];
        assert_eq!(
            hit_test_shapes(20.0, 20.0, &stack).as_deref(),
            Some("svg-l")
        );
        assert_eq!(
            hit_test_shapes(80.0, 80.0, &stack).as_deref(),
            Some("svg-l")
        );
        assert_eq!(hit_test_shapes(70.0, 25.0, &stack).as_deref(), Some("back"));

        // 1px vertical line in 512x512 downsampled to max_edge=128 (4:1) survives OR-pooling
        // and hits within the 4px screen tolerance.
        let mut thin_bgra = vec![0u8; 512 * 512 * 4];
        for y in 0..512usize {
            let i = (y * 512 + 255) * 4;
            thin_bgra[i + 3] = 255;
        }
        let thin_mask = CanvasHitMask::from_bgra_alpha(512, 512, &thin_bgra, 128, 8).unwrap();
        assert_eq!((thin_mask.width, thin_mask.height), (128, 128));
        let mut thin_svg = shape("thin-svg", 0.0, 0.0, 128.0, 128.0);
        thin_svg.fill = Color::TRANSPARENT;
        thin_svg.hit_mask = Some(thin_mask);
        let thin_stack = vec![back.clone(), thin_svg];
        // Line sits around x = 63.75 in 128px space: within 4px hits, far away clicks through.
        assert_eq!(
            hit_test_shapes(65.0, 64.0, &thin_stack).as_deref(),
            Some("thin-svg")
        );
        assert_eq!(
            hit_test_shapes(20.0, 64.0, &thin_stack).as_deref(),
            Some("back")
        );

        // Rotated 45deg mask: center solid square hits, transparent corner of AABB clicks through.
        let mut rot_bgra = vec![0u8; 64 * 64 * 4];
        for y in 20..44usize {
            for x in 20..44usize {
                let i = (y * 64 + x) * 4;
                rot_bgra[i + 3] = 255;
            }
        }
        let rot_mask = CanvasHitMask::from_bgra_alpha(64, 64, &rot_bgra, 256, 8).unwrap();
        let mut rot_svg = shape("rot-svg", 20.0, 20.0, 80.0, 80.0);
        rot_svg.rotation_degrees = 45.0;
        rot_svg.fill = Color::TRANSPARENT;
        rot_svg.hit_mask = Some(rot_mask);
        let rot_stack = vec![back, rot_svg];
        assert_eq!(
            hit_test_shapes(60.0, 60.0, &rot_stack).as_deref(),
            Some("rot-svg")
        );
        // Rotated AABB extends out near (60 - 56, 60 - 56) = (4, 4) with transparent corners.
        assert_eq!(
            hit_test_shapes(10.0, 10.0, &rot_stack).as_deref(),
            Some("back")
        );
    }

    #[test]
    fn quantize_canvas_icon_px_buckets() {
        assert_eq!(quantize_canvas_icon_px(px(0.0)), px(0.0));
        assert_eq!(quantize_canvas_icon_px(px(-3.0)), px(0.0));
        assert_eq!(quantize_canvas_icon_px(px(4.1)), px(4.0));
        assert_eq!(quantize_canvas_icon_px(px(13.2)), px(14.0));
        assert_eq!(quantize_canvas_icon_px(px(33.5)), px(32.0));
        assert_eq!(quantize_canvas_icon_px(px(34.5)), px(36.0));
        assert_eq!(quantize_canvas_icon_px(px(75.0)), px(72.0));
        assert_eq!(quantize_canvas_icon_px(px(77.0)), px(80.0));
    }

    #[test]
    fn hit_test_outline_honors_inner_and_outer_stroke_align() {
        let pt = |x: f32, y: f32| CanvasOutlinePoint {
            anchor: point(px(x), px(y)),
            handle_in: None,
            handle_out: None,
        };
        let rect_contour = |x0: f32, y0: f32, x1: f32, y1: f32| CanvasOutlineContour {
            points: vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)],
            closed: true,
        };

        let back = shape("back", 0.0, 0.0, 200.0, 200.0);

        // 100x100 unfilled box at (50, 50)..(150, 150) with 20px inner stroke band (50..150 minus 70..130).
        let mut inner = shape("inner", 50.0, 50.0, 100.0, 100.0);
        inner.fill = Color::TRANSPARENT;
        inner.stroke = Color::rgb8(0, 0, 0);
        inner.stroke_width = px(20.0);
        let mut inner_outline =
            CanvasOutline::single(rect_contour(50.0, 50.0, 150.0, 150.0).points, true);
        inner_outline.stroke_align = CanvasStrokeAlign::Inner;
        inner_outline.stroke_geometry = Some(Box::new(CanvasOutline {
            contours: vec![
                rect_contour(50.0, 50.0, 150.0, 150.0),
                rect_contour(70.0, 70.0, 130.0, 130.0),
            ],
            fill_rule: CanvasFillRule::EvenOdd,
            stroke_cap: CanvasStrokeCap::Butt,
            stroke_join: CanvasStrokeJoin::Miter,
            stroke_miter_limit: 4.0,
            stroke_align: CanvasStrokeAlign::Center,
            stroke_geometry: None,
        }));
        inner.outline = Some(inner_outline);

        let stack_inner = vec![back.clone(), inner];
        // Inside 20px inner band (x=65, y=100) hits; outside beyond 8px grab (x=35) misses; center hole (x=100) misses.
        assert_eq!(
            hit_test_shapes(65.0, 100.0, &stack_inner).as_deref(),
            Some("inner")
        );
        assert_eq!(
            hit_test_shapes(35.0, 100.0, &stack_inner).as_deref(),
            Some("back")
        );
        assert_eq!(
            hit_test_shapes(100.0, 100.0, &stack_inner).as_deref(),
            Some("back")
        );

        // 100x100 unfilled box with 20px outer stroke band (30..170 minus 50..150).
        let mut outer = shape("outer", 50.0, 50.0, 100.0, 100.0);
        outer.fill = Color::TRANSPARENT;
        outer.stroke = Color::rgb8(0, 0, 0);
        outer.stroke_width = px(20.0);
        let mut outer_outline =
            CanvasOutline::single(rect_contour(50.0, 50.0, 150.0, 150.0).points, true);
        outer_outline.stroke_align = CanvasStrokeAlign::Outer;
        outer_outline.stroke_geometry = Some(Box::new(CanvasOutline {
            contours: vec![
                rect_contour(30.0, 30.0, 170.0, 170.0),
                rect_contour(50.0, 50.0, 150.0, 150.0),
            ],
            fill_rule: CanvasFillRule::EvenOdd,
            stroke_cap: CanvasStrokeCap::Butt,
            stroke_join: CanvasStrokeJoin::Miter,
            stroke_miter_limit: 4.0,
            stroke_align: CanvasStrokeAlign::Center,
            stroke_geometry: None,
        }));
        outer.outline = Some(outer_outline);

        let stack_outer = vec![back, outer];
        // Inside 20px outer band (x=35, y=100) hits; center hole (x=100) clicks through to back.
        assert_eq!(
            hit_test_shapes(35.0, 100.0, &stack_outer).as_deref(),
            Some("outer")
        );
        assert_eq!(
            hit_test_shapes(100.0, 100.0, &stack_outer).as_deref(),
            Some("back")
        );
    }
}
