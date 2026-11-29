//! Canvas-ready selection marquee, selection overlay, and transform/anchor handles (DESIGN.md §9.2).
//!
//! Selection chrome lives on its own layer, separate from object rendering:
//! - Outlines and rotation stems paint via `canvas` + `PathBuilder::stroke(selection_width)`
//!   on a borderless container so Taffy's `absolute` coordinates have zero border-offset drift.
//! - [`CanvasHandle`] provides `10px` square (`frame.radius_min`) and circular handles with
//!   legacy-matched `selected` (`handle_color` fill + `1px` `handle_border`) and unselected
//!   (`handle_border` fill + `1px` `handle_color`) states.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, CursorStyle, IntoElement, MouseButton, ParentElement, PathBuilder, Pixels, Point,
    RenderOnce, Styled, Window, canvas, div, point, px,
};
use gpui_duckx_primitives::{resolve_theme, to_hsla};
use gpui_duckx_theme::{Density, Theme, layout};

/// One of the 8 scale handles around a selection box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScaleHandle {
    North,
    East,
    South,
    West,
    NorthWest,
    NorthEast,
    SouthEast,
    SouthWest,
}

impl ScaleHandle {
    /// All 8 handles (4 edge midpoints followed by 4 corners).
    pub const ALL: [ScaleHandle; 8] = [
        ScaleHandle::North,
        ScaleHandle::East,
        ScaleHandle::South,
        ScaleHandle::West,
        ScaleHandle::NorthWest,
        ScaleHandle::NorthEast,
        ScaleHandle::SouthEast,
        ScaleHandle::SouthWest,
    ];

    /// Returns `true` for the 4 corner handles (`NW`, `NE`, `SE`, `SW`).
    pub fn is_corner(self) -> bool {
        matches!(
            self,
            ScaleHandle::NorthWest
                | ScaleHandle::NorthEast
                | ScaleHandle::SouthEast
                | ScaleHandle::SouthWest
        )
    }

    /// Axis-aligned resize cursor for an unrotated box.
    pub fn cursor(self) -> CursorStyle {
        match self {
            ScaleHandle::North | ScaleHandle::South => CursorStyle::ResizeUpDown,
            ScaleHandle::East | ScaleHandle::West => CursorStyle::ResizeLeftRight,
            ScaleHandle::NorthWest | ScaleHandle::SouthEast => CursorStyle::ResizeUpLeftDownRight,
            ScaleHandle::NorthEast | ScaleHandle::SouthWest => CursorStyle::ResizeUpRightDownLeft,
        }
    }

    /// Orientation-aware resize cursor snapped to the nearest 45° sector under `rotation_degrees`.
    pub fn cursor_rotated(self, rotation_degrees: f32) -> CursorStyle {
        let base = match self {
            ScaleHandle::East => 0.0,
            ScaleHandle::SouthEast => 45.0,
            ScaleHandle::South => 90.0,
            ScaleHandle::SouthWest => 135.0,
            ScaleHandle::West => 180.0,
            ScaleHandle::NorthWest => 225.0,
            ScaleHandle::North => 270.0,
            ScaleHandle::NorthEast => 315.0,
        };
        let sector =
            (((base + rotation_degrees).rem_euclid(180.0) + 22.5) / 45.0).floor() as usize % 4;
        match sector {
            0 => CursorStyle::ResizeLeftRight,
            1 => CursorStyle::ResizeUpLeftDownRight,
            2 => CursorStyle::ResizeUpDown,
            _ => CursorStyle::ResizeUpRightDownLeft,
        }
    }
}

/// Identifies a specific interactive handle on [`SelectionOverlay`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectionHandle {
    Scale(ScaleHandle),
    Rotate,
    /// Per-corner radius handle (`0 = TL, 1 = TR, 2 = BR, 3 = BL`).
    CornerRadius(usize),
}

/// Geometric shape of a [`CanvasHandle`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HandleShape {
    /// Square handle using `theme.frame.radius_min` (`2px`).
    #[default]
    Square,
    /// Fully circular handle (rotation, corner radius, Bézier control points).
    Circle,
}

/// Reusable canvas handle primitive for scale, rotation, corner-radius, and path anchor points.
///
/// Mirrors legacy `Duckx-GPUI` handle polarity:
/// - `selected = true`: `handle_color` fill + `1px` `handle_border` stroke
/// - `selected = false` (e.g. unselected `[]` path anchor): `handle_border` fill + `1px` `handle_color` stroke
/// - `active = true`: emphasizes border width to `2px`
#[derive(IntoElement)]
pub struct CanvasHandle {
    shape: HandleShape,
    size: Pixels,
    selected: bool,
    active: bool,
    cursor: CursorStyle,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl CanvasHandle {
    /// Selected square handle (`10px`, `frame.radius_min`) for scale & seam grips.
    pub fn square() -> Self {
        Self {
            shape: HandleShape::Square,
            size: px(layout::SELECTION_HANDLE),
            selected: true,
            active: false,
            cursor: CursorStyle::PointingHand,
            theme: None,
            density: None,
        }
    }

    /// Selected circular handle (`10px`, `rounded_full`) for rotation & corner-radius grips.
    pub fn circle() -> Self {
        Self {
            shape: HandleShape::Circle,
            size: px(layout::SELECTION_HANDLE),
            selected: true,
            active: false,
            cursor: CursorStyle::PointingHand,
            theme: None,
            density: None,
        }
    }

    /// Square path/anchor point (`[]` when unselected, `■` when selected).
    pub fn anchor(selected: bool) -> Self {
        Self {
            shape: HandleShape::Square,
            size: px(layout::SELECTION_HANDLE),
            selected,
            active: false,
            cursor: CursorStyle::PointingHand,
            theme: None,
            density: None,
        }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    pub fn shape(mut self, shape: HandleShape) -> Self {
        self.shape = shape;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn cursor(mut self, cursor: CursorStyle) -> Self {
        self.cursor = cursor;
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

impl RenderOnce for CanvasHandle {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let accent = to_hsla(theme.handle.handle_color);
        let contrast = to_hsla(theme.handle.handle_border);
        let (bg, border) = if self.selected {
            (accent, contrast)
        } else {
            (contrast, accent)
        };

        let d = div()
            .w(self.size)
            .h(self.size)
            .bg(bg)
            .border_color(border)
            .cursor(self.cursor);
        let d = if self.active {
            d.border_2()
        } else {
            d.border_1()
        };

        match self.shape {
            HandleShape::Square => d.rounded(px(theme.frame.radius_min)),
            HandleShape::Circle => d.rounded_full(),
        }
    }
}

fn midpoint(a: Point<Pixels>, b: Point<Pixels>) -> Point<Pixels> {
    point((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
}

/// Rotates `target` around `center` by `degrees` clockwise in screen space (`+x` right, `+y` down).
pub fn rotate_point(center: Point<Pixels>, target: Point<Pixels>, degrees: f32) -> Point<Pixels> {
    if degrees.abs() < 1e-5 {
        return target;
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    let dx = (target.x - center.x).as_f32();
    let dy = (target.y - center.y).as_f32();
    point(
        center.x + px(dx * cos - dy * sin),
        center.y + px(dx * sin + dy * cos),
    )
}

/// Returns `[TL, TR, BR, BL]` for a `width × height` box rotated around its center `(w/2, h/2)`.
pub fn box_corners(width: Pixels, height: Pixels, rotation_degrees: f32) -> [Point<Pixels>; 4] {
    let center = point(width * 0.5, height * 0.5);
    let raw = [
        point(px(0.0), px(0.0)),
        point(width, px(0.0)),
        point(width, height),
        point(px(0.0), height),
    ];
    if rotation_degrees.abs() < 1e-5 {
        raw
    } else {
        raw.map(|p| rotate_point(center, p, rotation_degrees))
    }
}

/// Returns the 4 edge midpoints `[N, E, S, W]` for oriented corners `[TL, TR, BR, BL]`.
pub fn edge_midpoints(corners: [Point<Pixels>; 4]) -> [Point<Pixels>; 4] {
    [
        midpoint(corners[0], corners[1]),
        midpoint(corners[1], corners[2]),
        midpoint(corners[2], corners[3]),
        midpoint(corners[3], corners[0]),
    ]
}

/// Returns the clockwise screen-space angle (in degrees) of the top edge `corners[0] -> corners[1]`.
pub fn corners_rotation_degrees(corners: [Point<Pixels>; 4]) -> f32 {
    let dx = (corners[1].x - corners[0].x).as_f32();
    let dy = (corners[1].y - corners[0].y).as_f32();
    if dx * dx + dy * dy < 1e-6 {
        0.0
    } else {
        dy.atan2(dx).to_degrees()
    }
}

/// Computes the rotation handle position offset outward from the top edge midpoint (`corners[0] -> corners[1]`).
pub fn rotation_handle_point(corners: [Point<Pixels>; 4], offset: Pixels) -> Point<Pixels> {
    let top_mid = midpoint(corners[0], corners[1]);
    let dx = (corners[1].x - corners[0].x).as_f32();
    let dy = (corners[1].y - corners[0].y).as_f32();
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        return point(top_mid.x, top_mid.y - offset);
    }
    let nx = dy / len;
    let ny = -dx / len;
    let off = offset.as_f32();
    point(top_mid.x + px(nx * off), top_mid.y + px(ny * off))
}

/// Computes the perpendicular rotation handle position from the midpoint of a line segment.
pub fn line_rotation_handle_point(
    start: Point<Pixels>,
    end: Point<Pixels>,
    offset: Pixels,
) -> Point<Pixels> {
    let mid = midpoint(start, end);
    let dx = (end.x - start.x).as_f32();
    let dy = (end.y - start.y).as_f32();
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        return point(mid.x, mid.y - offset);
    }
    let nx = dy / len;
    let ny = -dx / len;
    let off = offset.as_f32();
    point(mid.x + px(nx * off), mid.y + px(ny * off))
}

/// Computes the 4 inner corner-radius handle centers `[TL, TR, BR, BL]` along corner bisectors,
/// matching legacy `Duckx-GPUI` (`inset = radii[i].clamp(0, max_r).max(min_inset.min(max_r))`).
pub fn corner_radius_handle_points(
    corners: [Point<Pixels>; 4],
    radii: [f32; 4],
    min_inset: f32,
) -> [Point<Pixels>; 4] {
    let unit_and_len = |from: Point<Pixels>, to: Point<Pixels>| -> ((f32, f32), f32) {
        let dx = (to.x - from.x).as_f32();
        let dy = (to.y - from.y).as_f32();
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-3 {
            ((0.0, 0.0), 0.0)
        } else {
            ((dx / len, dy / len), len)
        }
    };

    let mut positions = [point(px(0.0), px(0.0)); 4];
    for i in 0..4 {
        let corner = corners[i];
        let next = corners[(i + 1) % 4];
        let prev = corners[(i + 3) % 4];
        let ((ux1, uy1), len_next) = unit_and_len(corner, next);
        let ((ux2, uy2), len_prev) = unit_and_len(corner, prev);
        let max_r = (len_next * 0.5).min(len_prev * 0.5);
        let inset = radii[i].clamp(0.0, max_r).max(min_inset.min(max_r));
        positions[i] = point(
            corner.x + px(inset * (ux1 + ux2)),
            corner.y + px(inset * (uy1 + uy2)),
        );
    }
    positions
}

/// Rubber-band marquee rectangle (`1px` border regardless of zoom).
#[derive(IntoElement)]
pub struct SelectionMarquee {
    origin: Option<Point<Pixels>>,
    width: Pixels,
    height: Pixels,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl SelectionMarquee {
    pub fn new(width: Pixels, height: Pixels) -> Self {
        Self {
            origin: None,
            width,
            height,
            theme: None,
            density: None,
        }
    }

    /// Creates an absolutely positioned marquee from screen/layer `bounds`.
    pub fn from_bounds(bounds: Bounds<Pixels>) -> Self {
        Self::new(bounds.size.width, bounds.size.height).origin(bounds.origin)
    }

    /// Positions the marquee absolutely at `origin` within its parent canvas layer.
    pub fn origin(mut self, origin: Point<Pixels>) -> Self {
        self.origin = Some(origin);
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

impl RenderOnce for SelectionMarquee {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let accent = theme.handle.handle_color;
        div()
            .when_some(self.origin, |d, o| d.absolute().left(o.x).top(o.y))
            .w(self.width)
            .h(self.height)
            .bg(to_hsla(accent.opacity(0.10)))
            .border_1()
            .border_color(to_hsla(accent))
    }
}

type ScaleHandleCallback = Rc<dyn Fn(ScaleHandle, Point<Pixels>, &mut Window, &mut App)>;
type PointCallback = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type RadiusHandleCallback = Rc<dyn Fn(usize, Point<Pixels>, &mut Window, &mut App)>;

struct HandleSpec {
    kind: SelectionHandle,
    shape: HandleShape,
    selected: bool,
    hit_size: Option<f32>,
    pos: Point<Pixels>,
    cursor: CursorStyle,
    on_down: Option<PointCallback>,
}

struct BoxFrame {
    corners: [Point<Pixels>; 4],
    mids: [Point<Pixels>; 4],
    rot_pt: Point<Pixels>,
    rot_deg: f32,
}

#[derive(Clone, Copy)]
enum SelectionGeometry {
    Box {
        width: Pixels,
        height: Pixels,
        rotation_degrees: f32,
    },
    Corners([Point<Pixels>; 4]),
    Line {
        start: Point<Pixels>,
        end: Point<Pixels>,
    },
}

/// Canvas-ready selection overlay supporting box bounds, rotated corners, line endpoints,
/// optional per-corner radius handles, active handle emphasis, and pointer callbacks (`DESIGN.md` §9.2).
#[derive(IntoElement)]
pub struct SelectionOverlay {
    geometry: SelectionGeometry,
    show_outline: bool,
    show_scale_handles: bool,
    show_corner_handles: bool,
    show_rotation_handle: bool,
    corner_radii: Option<[f32; 4]>,
    active_handle: Option<SelectionHandle>,
    on_scale_handle_down: Option<ScaleHandleCallback>,
    on_rotate_handle_down: Option<PointCallback>,
    on_radius_handle_down: Option<RadiusHandleCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl SelectionOverlay {
    /// Creates an overlay sized to a local `width × height` object box.
    pub fn new(width: Pixels, height: Pixels) -> Self {
        Self {
            geometry: SelectionGeometry::Box {
                width,
                height,
                rotation_degrees: 0.0,
            },
            show_outline: true,
            show_scale_handles: true,
            show_corner_handles: true,
            show_rotation_handle: true,
            corner_radii: None,
            active_handle: None,
            on_scale_handle_down: None,
            on_rotate_handle_down: None,
            on_radius_handle_down: None,
            theme: None,
            density: None,
        }
    }

    /// Creates a full-layer overlay from arbitrary oriented corners `[TL, TR, BR, BL]` in layer space.
    pub fn from_corners(corners: [Point<Pixels>; 4]) -> Self {
        Self {
            geometry: SelectionGeometry::Corners(corners),
            ..Self::new(px(0.0), px(0.0))
        }
    }

    /// Creates a full-layer overlay for a line segment (`start -> end` in layer space).
    pub fn line(start: Point<Pixels>, end: Point<Pixels>) -> Self {
        Self {
            geometry: SelectionGeometry::Line { start, end },
            ..Self::new(px(0.0), px(0.0))
        }
    }

    /// Rotates a box overlay around its center `(width/2, height/2)` in clockwise screen degrees.
    pub fn rotation_degrees(mut self, degrees: f32) -> Self {
        if let SelectionGeometry::Box {
            ref mut rotation_degrees,
            ..
        } = self.geometry
        {
            *rotation_degrees = degrees;
        }
        self
    }

    pub fn show_outline(mut self, show: bool) -> Self {
        self.show_outline = show;
        self
    }

    pub fn show_scale_handles(mut self, show: bool) -> Self {
        self.show_scale_handles = show;
        self
    }

    /// When `false`, box overlays omit the four corner scale handles and keep the edge handles.
    /// Defaults to `true`.
    pub fn show_corner_handles(mut self, show: bool) -> Self {
        self.show_corner_handles = show;
        self
    }

    pub fn show_rotation_handle(mut self, show: bool) -> Self {
        self.show_rotation_handle = show;
        self
    }

    /// Enables 4 uniform corner-radius handles inset from the box corners.
    pub fn corner_radius(mut self, radius: f32) -> Self {
        self.corner_radii = Some([radius; 4]);
        self
    }

    /// Enables or clears per-corner radius handles (`[TL, TR, BR, BL]`).
    pub fn corner_radii(mut self, radii: Option<[f32; 4]>) -> Self {
        self.corner_radii = radii;
        self
    }

    /// Highlights the active/dragged handle (`12px`, `2px` border).
    pub fn active_handle(mut self, active: Option<SelectionHandle>) -> Self {
        self.active_handle = active;
        self
    }

    pub fn on_scale_handle_down(
        mut self,
        cb: impl Fn(ScaleHandle, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_scale_handle_down = Some(Rc::new(cb));
        self
    }

    pub fn on_rotate_handle_down(
        mut self,
        cb: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_rotate_handle_down = Some(Rc::new(cb));
        self
    }

    pub fn on_radius_handle_down(
        mut self,
        cb: impl Fn(usize, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_radius_handle_down = Some(Rc::new(cb));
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

    fn paint_quad_layer(
        corners: [Point<Pixels>; 4],
        top_mid: Point<Pixels>,
        rot_pt: Point<Pixels>,
        stroke_w: f32,
        stroke_color: gpui::Hsla,
        show_outline: bool,
        show_rot: bool,
    ) -> impl IntoElement {
        canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let o = bounds.origin;
                if show_outline {
                    let mut pb = PathBuilder::stroke(px(stroke_w));
                    pb.move_to(point(o.x + corners[0].x, o.y + corners[0].y));
                    pb.line_to(point(o.x + corners[1].x, o.y + corners[1].y));
                    pb.line_to(point(o.x + corners[2].x, o.y + corners[2].y));
                    pb.line_to(point(o.x + corners[3].x, o.y + corners[3].y));
                    pb.close();
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, stroke_color);
                    }
                }
                if show_rot {
                    let mut stem = PathBuilder::stroke(px(stroke_w));
                    stem.move_to(point(o.x + top_mid.x, o.y + top_mid.y));
                    stem.line_to(point(o.x + rot_pt.x, o.y + rot_pt.y));
                    if let Ok(path) = stem.build() {
                        window.paint_path(path, stroke_color);
                    }
                }
            },
        )
        .absolute()
        .inset_0()
    }

    fn slot_geometry(&self, handle: SelectionHandle, base_size: f32) -> (bool, f32, f32) {
        let is_active = self.active_handle == Some(handle);
        let slot_size = if is_active {
            base_size + 2.0
        } else {
            base_size
        };
        (is_active, slot_size, slot_size * 0.5)
    }

    fn handle_slot(&self, spec: HandleSpec, theme: &Theme, density: Density) -> gpui::Div {
        let (is_active, slot_size, _) = self.slot_geometry(spec.kind, layout::SELECTION_HANDLE);
        let box_size = spec.hit_size.unwrap_or(slot_size).max(slot_size);
        let box_half = box_size * 0.5;
        div()
            .absolute()
            .left(spec.pos.x - px(box_half))
            .top(spec.pos.y - px(box_half))
            .w(px(box_size))
            .h(px(box_size))
            .flex()
            .items_center()
            .justify_center()
            .cursor(spec.cursor)
            .when_some(spec.on_down, |el, f| {
                el.on_mouse_down(MouseButton::Left, move |ev, w, cx| {
                    cx.stop_propagation();
                    f(ev.position, w, cx);
                })
            })
            .child(
                CanvasHandle::square()
                    .shape(spec.shape)
                    .size(px(slot_size))
                    .selected(spec.selected)
                    .active(is_active)
                    .cursor(spec.cursor)
                    .theme(theme.clone())
                    .density(density),
            )
    }
}

impl RenderOnce for SelectionOverlay {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme.clone(), self.density);
        let rot_offset = px(layout::ROTATION_HANDLE_OFFSET);
        let stroke_w = theme.handle.selection_width.max(1.0);
        let stroke_color = to_hsla(theme.handle.handle_color);

        let show_outline = self.show_outline;
        let show_rot = self.show_rotation_handle;

        match self.geometry {
            SelectionGeometry::Box {
                width,
                height,
                rotation_degrees,
            } => {
                let corners = box_corners(width, height, rotation_degrees);
                let mids = edge_midpoints(corners);
                let rot_pt = rotation_handle_point(corners, rot_offset);
                let paint_layer = Self::paint_quad_layer(
                    corners,
                    mids[0],
                    rot_pt,
                    stroke_w,
                    stroke_color,
                    show_outline,
                    show_rot,
                );
                let root = div().relative().w(width).h(height).child(paint_layer);
                let frame = BoxFrame {
                    corners,
                    mids,
                    rot_pt,
                    rot_deg: rotation_degrees,
                };
                self.append_box_handles(root, frame, &theme, density)
            }
            SelectionGeometry::Corners(corners) => {
                let mids = edge_midpoints(corners);
                let rot_pt = rotation_handle_point(corners, rot_offset);
                let rot_deg = corners_rotation_degrees(corners);
                let paint_layer = Self::paint_quad_layer(
                    corners,
                    mids[0],
                    rot_pt,
                    stroke_w,
                    stroke_color,
                    show_outline,
                    show_rot,
                );
                let root = div().absolute().inset_0().child(paint_layer);
                let frame = BoxFrame {
                    corners,
                    mids,
                    rot_pt,
                    rot_deg,
                };
                self.append_box_handles(root, frame, &theme, density)
            }
            SelectionGeometry::Line { start, end } => {
                let line_mid = midpoint(start, end);
                let rot_pt = line_rotation_handle_point(start, end, rot_offset);

                let paint_layer = canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        let o = bounds.origin;
                        if show_outline {
                            let mut pb = PathBuilder::stroke(px(stroke_w));
                            pb.move_to(point(o.x + start.x, o.y + start.y));
                            pb.line_to(point(o.x + end.x, o.y + end.y));
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, stroke_color);
                            }
                        }
                        if show_rot {
                            let mut stem = PathBuilder::stroke(px(stroke_w));
                            stem.move_to(point(o.x + line_mid.x, o.y + line_mid.y));
                            stem.line_to(point(o.x + rot_pt.x, o.y + rot_pt.y));
                            if let Ok(path) = stem.build() {
                                window.paint_path(path, stroke_color);
                            }
                        }
                    },
                )
                .absolute()
                .inset_0();

                let mut root = div().absolute().inset_0().child(paint_layer);

                if self.show_rotation_handle {
                    root = root.child(self.handle_slot(
                        HandleSpec {
                            kind: SelectionHandle::Rotate,
                            shape: HandleShape::Circle,
                            selected: true,
                            hit_size: None,
                            pos: rot_pt,
                            cursor: CursorStyle::PointingHand,
                            on_down: self.on_rotate_handle_down.clone(),
                        },
                        &theme,
                        density,
                    ));
                }

                if self.show_scale_handles {
                    for (handle, pos) in [(ScaleHandle::West, start), (ScaleHandle::East, end)] {
                        let cb = self.on_scale_handle_down.clone().map(|f| {
                            Rc::new(move |pt, w: &mut Window, cx: &mut App| f(handle, pt, w, cx))
                                as PointCallback
                        });
                        root = root.child(self.handle_slot(
                            HandleSpec {
                                kind: SelectionHandle::Scale(handle),
                                shape: HandleShape::Circle,
                                selected: false,
                                hit_size: Some(16.0),
                                pos,
                                cursor: CursorStyle::PointingHand,
                                on_down: cb,
                            },
                            &theme,
                            density,
                        ));
                    }
                }

                root
            }
        }
    }
}

impl SelectionOverlay {
    fn append_box_handles(
        &self,
        mut root: gpui::Div,
        frame: BoxFrame,
        theme: &Theme,
        density: Density,
    ) -> gpui::Div {
        if self.show_rotation_handle {
            root = root.child(self.handle_slot(
                HandleSpec {
                    kind: SelectionHandle::Rotate,
                    shape: HandleShape::Circle,
                    selected: true,
                    hit_size: None,
                    pos: frame.rot_pt,
                    cursor: CursorStyle::PointingHand,
                    on_down: self.on_rotate_handle_down.clone(),
                },
                theme,
                density,
            ));
        }

        if self.show_scale_handles {
            let handle_positions = [
                (ScaleHandle::North, frame.mids[0]),
                (ScaleHandle::East, frame.mids[1]),
                (ScaleHandle::South, frame.mids[2]),
                (ScaleHandle::West, frame.mids[3]),
                (ScaleHandle::NorthWest, frame.corners[0]),
                (ScaleHandle::NorthEast, frame.corners[1]),
                (ScaleHandle::SouthEast, frame.corners[2]),
                (ScaleHandle::SouthWest, frame.corners[3]),
            ];
            for (handle, pos) in handle_positions {
                if handle.is_corner() && !self.show_corner_handles {
                    continue;
                }
                let cb = self.on_scale_handle_down.clone().map(|f| {
                    Rc::new(move |pt, w: &mut Window, cx: &mut App| f(handle, pt, w, cx))
                        as PointCallback
                });
                root = root.child(self.handle_slot(
                    HandleSpec {
                        kind: SelectionHandle::Scale(handle),
                        shape: HandleShape::Square,
                        selected: true,
                        hit_size: None,
                        pos,
                        cursor: handle.cursor_rotated(frame.rot_deg),
                        on_down: cb,
                    },
                    theme,
                    density,
                ));
            }
        }

        if let Some(radii) = self.corner_radii {
            let half = layout::SELECTION_HANDLE * 0.5;
            for (i, pos) in corner_radius_handle_points(frame.corners, radii, half)
                .into_iter()
                .enumerate()
            {
                let cb = self.on_radius_handle_down.clone().map(|f| {
                    Rc::new(move |pt, w: &mut Window, cx: &mut App| f(i, pt, w, cx))
                        as PointCallback
                });
                root = root.child(self.handle_slot(
                    HandleSpec {
                        kind: SelectionHandle::CornerRadius(i),
                        shape: HandleShape::Circle,
                        selected: true,
                        hit_size: None,
                        pos,
                        cursor: CursorStyle::PointingHand,
                        on_down: cb,
                    },
                    theme,
                    density,
                ));
            }
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_pt_near(actual: Point<Pixels>, expected: Point<Pixels>) {
        const EPS: f32 = 1e-3;
        assert!(
            (actual.x - expected.x).as_f32().abs() <= EPS
                && (actual.y - expected.y).as_f32().abs() <= EPS,
            "expected {:?}, got {:?}",
            expected,
            actual
        );
    }

    #[test]
    fn box_corners_and_midpoints_at_zero_and_90_degrees() {
        let c0 = box_corners(px(100.0), px(50.0), 0.0);
        assert_pt_near(c0[0], point(px(0.0), px(0.0)));
        assert_pt_near(c0[1], point(px(100.0), px(0.0)));
        assert_pt_near(c0[2], point(px(100.0), px(50.0)));
        assert_pt_near(c0[3], point(px(0.0), px(50.0)));

        let m0 = edge_midpoints(c0);
        assert_pt_near(m0[0], point(px(50.0), px(0.0)));
        assert_pt_near(m0[1], point(px(100.0), px(25.0)));
        assert_pt_near(m0[2], point(px(50.0), px(50.0)));
        assert_pt_near(m0[3], point(px(0.0), px(25.0)));

        let c90 = box_corners(px(100.0), px(50.0), 90.0);
        assert_pt_near(c90[0], point(px(75.0), px(-25.0)));
        assert_pt_near(c90[1], point(px(75.0), px(75.0)));
        assert_pt_near(c90[2], point(px(25.0), px(75.0)));
        assert_pt_near(c90[3], point(px(25.0), px(-25.0)));

        let m90 = edge_midpoints(c90);
        assert_pt_near(m90[0], point(px(75.0), px(25.0)));
        assert_pt_near(m90[1], point(px(50.0), px(75.0)));
        assert_pt_near(m90[2], point(px(25.0), px(25.0)));
        assert_pt_near(m90[3], point(px(50.0), px(-25.0)));
    }

    #[test]
    fn rotation_handle_offsets_along_outward_top_normal() {
        let c0 = box_corners(px(100.0), px(50.0), 0.0);
        assert_pt_near(
            rotation_handle_point(c0, px(22.0)),
            point(px(50.0), px(-22.0)),
        );

        let c90 = box_corners(px(100.0), px(50.0), 90.0);
        assert_pt_near(
            rotation_handle_point(c90, px(22.0)),
            point(px(97.0), px(25.0)),
        );
    }

    #[test]
    fn corner_radius_handle_positions_clamp_and_respect_min_inset() {
        let corners = box_corners(px(100.0), px(60.0), 0.0);

        let normal = corner_radius_handle_points(corners, [12.0; 4], 5.0);
        assert_pt_near(normal[0], point(px(12.0), px(12.0)));
        assert_pt_near(normal[1], point(px(88.0), px(12.0)));
        assert_pt_near(normal[2], point(px(88.0), px(48.0)));
        assert_pt_near(normal[3], point(px(12.0), px(48.0)));

        let zero = corner_radius_handle_points(corners, [0.0; 4], 5.0);
        assert_pt_near(zero[0], point(px(5.0), px(5.0)));
        assert_pt_near(zero[1], point(px(95.0), px(5.0)));
        assert_pt_near(zero[2], point(px(95.0), px(55.0)));
        assert_pt_near(zero[3], point(px(5.0), px(55.0)));

        let clamped = corner_radius_handle_points(corners, [120.0; 4], 5.0);
        assert_pt_near(clamped[0], point(px(30.0), px(30.0)));
        assert_pt_near(clamped[1], point(px(70.0), px(30.0)));
        assert_pt_near(clamped[2], point(px(70.0), px(30.0)));
        assert_pt_near(clamped[3], point(px(30.0), px(30.0)));
    }

    #[test]
    fn rotated_scale_cursors_snap_to_nearest_45_degree_sector() {
        assert_eq!(
            ScaleHandle::East.cursor_rotated(0.0),
            CursorStyle::ResizeLeftRight
        );
        assert_eq!(
            ScaleHandle::North.cursor_rotated(0.0),
            CursorStyle::ResizeUpDown
        );
        assert_eq!(
            ScaleHandle::NorthWest.cursor_rotated(0.0),
            CursorStyle::ResizeUpLeftDownRight
        );
        assert_eq!(
            ScaleHandle::NorthEast.cursor_rotated(0.0),
            CursorStyle::ResizeUpRightDownLeft
        );

        assert_eq!(
            ScaleHandle::East.cursor_rotated(45.0),
            CursorStyle::ResizeUpLeftDownRight
        );
        assert_eq!(
            ScaleHandle::North.cursor_rotated(45.0),
            CursorStyle::ResizeUpRightDownLeft
        );
        assert_eq!(
            ScaleHandle::NorthWest.cursor_rotated(45.0),
            CursorStyle::ResizeUpDown
        );

        assert_eq!(
            ScaleHandle::East.cursor_rotated(90.0),
            CursorStyle::ResizeUpDown
        );
        assert_eq!(
            ScaleHandle::North.cursor_rotated(90.0),
            CursorStyle::ResizeLeftRight
        );
        assert_eq!(
            ScaleHandle::NorthWest.cursor_rotated(90.0),
            CursorStyle::ResizeUpRightDownLeft
        );
    }

    #[test]
    fn show_corner_handles_defaults_true_and_builder_sets_false() {
        let overlay = SelectionOverlay::new(px(10.0), px(10.0));
        assert!(overlay.show_corner_handles);
        assert!(!overlay.show_corner_handles(false).show_corner_handles);
    }
}
