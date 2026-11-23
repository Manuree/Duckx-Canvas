//! Canvas surface: background, minor/major workspace grid, and axis-aligned shapes.
//!
//! The stage does not own a document. A parent projects world objects into
//! [`CanvasShape`]s and turns pointer events into operators.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    App, BorderStyle, Bounds, Corners, CursorStyle, Edges, ExternalPaths, Font, FontFeatures,
    FontStyle, FontWeight, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, PathBuilder, Pixels, Point, RenderImage, RenderOnce, ScrollDelta,
    ScrollWheelEvent, SharedString, Size, StrikethroughStyle, Styled, TextAlign, TextRun, Window,
    canvas, div, fill, point, px, quad, size, transparent_black,
};
use gpui_duckx_primitives::{resolve_theme, to_hsla};
use gpui_duckx_theme::{Color, Density, Theme};

use crate::selection::box_corners;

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
    /// Decoded picture. When rotation is near zero it fills `origin`/`size`.
    /// A rotated shape expects this texture already baked into the axis-aligned
    /// bounds of the rotated box, with transparent corners.
    pub image: Option<Arc<RenderImage>>,
    /// Glyphs painted inside the box, inset by the label's padding.
    pub label: Option<CanvasLabel>,
    /// Screen-space cubic outline. When set, fill and stroke follow these points
    /// instead of the box. Images and text leave this empty.
    pub outline: Option<CanvasOutline>,
}

/// One anchor in stage pixels. Handle fields are screen positions, not offsets.
/// `None` means the handle sits on the anchor.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasOutlinePoint {
    pub anchor: Point<Pixels>,
    pub handle_in: Option<Point<Pixels>>,
    pub handle_out: Option<Point<Pixels>>,
}

/// Closed or open cubic outline in stage pixels, before the stage origin is added.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasOutline {
    pub points: Vec<CanvasOutlinePoint>,
    pub closed: bool,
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
}

/// Horizontal alignment for [`CanvasLabel`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasTextAlign {
    Left,
    Center,
    Right,
}

impl CanvasTextAlign {
    fn gpui(self) -> TextAlign {
        match self {
            Self::Left => TextAlign::Left,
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
    /// Platform click count. `2` is a double-click. Move and up events report `1`.
    pub click_count: usize,
    pub button: PointerButton,
}

/// Front-most shape whose axis-aligned bounds contain `(x, y)`.
pub fn hit_test_shapes(x: f32, y: f32, shapes: &[CanvasShape]) -> Option<SharedString> {
    shapes.iter().rev().find_map(|shape| {
        let corners = shape_corners(shape);
        if point_in_quad(x, y, corners) {
            Some(shape.id.clone())
        } else {
            None
        }
    })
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

type PointerCallback = Rc<dyn Fn(CanvasPointer, &mut Window, &mut App)>;
type ResizeCallback = Rc<dyn Fn(Size<Pixels>, &mut Window, &mut App)>;
type ScrollCallback = Rc<dyn Fn(Point<Pixels>, f32, &mut Window, &mut App)>;
type PanCallback = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type FilesCallback = Rc<dyn Fn(Point<Pixels>, Vec<PathBuf>, &mut Window, &mut App)>;

/// Screen pixels of one base grid cell before the lattice coarsens.
const MINOR_SCREEN_MIN: f32 = 16.0;
/// One stronger line for every this many minor divisions.
const MAJOR_EVERY: i64 = 10;
const MAX_GRID_STROKES: u128 = 6000;
/// Share of `canvas.grid` composited over `canvas.bg`. The token is already a
/// light gray, so a low alpha disappears into the page.
const MINOR_OPACITY: f32 = 0.85;
const MAJOR_OPACITY: f32 = 1.0;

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
    shapes: Vec<CanvasShape>,
    grid: Option<CanvasGrid>,
    crosshair: bool,
    reported_size: Size<Pixels>,
    track_bounds: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    on_pointer_down: Option<PointerCallback>,
    on_pointer_move: Option<PointerCallback>,
    on_pointer_up: Option<PointerCallback>,
    on_scroll: Option<ScrollCallback>,
    on_pan: Option<PanCallback>,
    on_resize: Option<ResizeCallback>,
    on_files_dropped: Option<FilesCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl CanvasStage {
    pub fn new(shapes: Vec<CanvasShape>) -> Self {
        Self {
            shapes,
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
            on_pan: None,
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

    /// Middle-button drag. `delta` is the screen-pixel movement since the last event.
    pub fn on_pan(mut self, cb: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_pan = Some(Rc::new(cb));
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
    shift: bool,
    click_count: usize,
    button: PointerButton,
    shapes: &[CanvasShape],
) -> CanvasPointer {
    let local = point(position.x - bounds.origin.x, position.y - bounds.origin.y);
    let hit = hit_test_shapes(local.x.as_f32(), local.y.as_f32(), shapes);
    CanvasPointer {
        position: local,
        hit,
        shift,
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
    window: &mut Window,
) {
    let Some(lattice) = grid_lattice(grid, bounds.size) else {
        return;
    };
    let minor_color = color.opacity(MINOR_OPACITY).over(bg);
    let major_color = color.opacity(MAJOR_OPACITY).over(bg);
    let ox = grid.origin.x.as_f32();
    let oy = grid.origin.y.as_f32();
    let left = bounds.origin.x.as_f32();
    let top = bounds.origin.y.as_f32();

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

fn wheel_delta(delta: ScrollDelta) -> f32 {
    match delta {
        ScrollDelta::Pixels(pixels) => {
            if pixels.y.abs() >= px(0.01) {
                pixels.y.as_f32()
            } else {
                pixels.x.as_f32()
            }
        }
        ScrollDelta::Lines(lines) => {
            if lines.y.abs() >= 0.01 {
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
        let shapes = self.shapes;
        let grid = self.grid;
        let bounds_cell = Rc::new(Cell::new(None));
        let paint_shapes = shapes.clone();
        let reported = self.reported_size;
        let on_resize = self.on_resize.clone();
        let pan_gesture = window.use_state(cx, |_, _| PanGesture {
            active: false,
            last: point(px(0.0), px(0.0)),
        });
        let panning = pan_gesture.read(cx).active;

        let mut stage = div()
            .id("canvas-stage")
            .size_full()
            .overflow_hidden()
            .when(panning, |d| d.cursor(CursorStyle::ClosedHand))
            .when(!panning && self.crosshair, |d| {
                d.cursor(CursorStyle::Crosshair)
            })
            .child(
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
                            paint_grid(bounds, grid, grid_color, bg_color, window);
                        }
                        for shape in &paint_shapes {
                            let empty_box =
                                shape.size.width <= px(0.0) || shape.size.height <= px(0.0);
                            if empty_box && shape.outline.is_none() {
                                continue;
                            }
                            if let Some(image) = &shape.image {
                                let _ = window.paint_image(
                                    image_paint_bounds(bounds, shape),
                                    Corners::all(px(0.0)),
                                    Arc::clone(image),
                                    0,
                                    false,
                                );
                                continue;
                            }
                            paint_shape_box(bounds, shape, window);
                            if let Some(label) = &shape.label {
                                paint_label(bounds, shape, label, window, cx);
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );

        let down = self.on_pointer_down;
        let move_cb = self.on_pointer_move;
        let up = self.on_pointer_up;
        let on_scroll = self.on_scroll;
        let on_pan = self.on_pan;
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
                            ev.modifiers.shift,
                            ev.click_count,
                            PointerButton::Primary,
                            &shapes_down,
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
                        ev.modifiers.shift,
                        1,
                        PointerButton::Primary,
                        &shapes_move,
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
                        ev.modifiers.shift,
                        1,
                        PointerButton::Primary,
                        &shapes_up,
                    ),
                    window,
                    cx,
                );
            });
        }
        if let Some(cb) = on_scroll {
            let bounds_cell = bounds_cell.clone();
            stage = stage.on_scroll_wheel(move |ev: &ScrollWheelEvent, window, cx| {
                let Some(bounds) = bounds_cell.get() else {
                    return;
                };
                let delta = wheel_delta(ev.delta);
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
            stage = stage.on_drop(move |paths: &ExternalPaths, window, cx| {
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
        if let Some(cb) = on_pan {
            let gesture = pan_gesture.clone();
            stage = stage.on_mouse_down(MouseButton::Middle, {
                let gesture = gesture.clone();
                move |ev: &MouseDownEvent, _, cx| {
                    gesture.update(cx, |state, cx| {
                        state.active = true;
                        state.last = ev.position;
                        cx.notify();
                    });
                    cx.stop_propagation();
                }
            });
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
            stage = stage.on_mouse_up(MouseButton::Middle, move |_, _, cx| {
                gesture.update(cx, |state, cx| {
                    if state.active {
                        state.active = false;
                        cx.notify();
                    }
                });
            });
        }

        stage
    }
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

fn paint_shape_box(stage: Bounds<Pixels>, shape: &CanvasShape, window: &mut Window) {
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
        window.paint_quad(quad(
            shape_bounds(stage, shape),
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

fn paint_outline(
    stage: Bounds<Pixels>,
    shape: &CanvasShape,
    outline: &CanvasOutline,
    window: &mut Window,
) {
    if outline.points.is_empty() {
        return;
    }
    let fill = to_hsla(shape.fill);
    let stroke_color = to_hsla(shape.stroke);
    let stroke_width = shape.stroke_width.max(px(0.0));
    let draw_stroke = stroke_width > px(0.0) && shape.stroke.a > 0.001;
    if shape.fill.a > 0.001 {
        let mut fill_path = PathBuilder::fill();
        trace_outline(&mut fill_path, stage, outline);
        if let Ok(path) = fill_path.build() {
            window.paint_path(path, fill);
        }
    }
    if draw_stroke {
        let mut stroke_path = PathBuilder::stroke(stroke_width);
        if shape.stroke_dashed {
            stroke_path = stroke_path.dash_array(&[px(6.0), px(4.0)]);
        }
        trace_outline(&mut stroke_path, stage, outline);
        if let Ok(path) = stroke_path.build() {
            window.paint_path(path, stroke_color);
        }
    }
}

fn trace_outline(path: &mut PathBuilder, stage: Bounds<Pixels>, outline: &CanvasOutline) {
    let start = stage_px(stage, outline.points[0].anchor);
    path.move_to(start);
    let count = outline.points.len();
    let segments = if outline.closed {
        count
    } else {
        count.saturating_sub(1)
    };
    for index in 0..segments {
        let current = &outline.points[index];
        let next = &outline.points[(index + 1) % count];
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
    if outline.closed {
        path.close();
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
    let pad_x = label.padding_x.max(px(0.0));
    let pad_y = label.padding_y.max(px(0.0));
    let wrap = (box_bounds.size.width - pad_x * 2.0).max(px(1.0));
    let color = to_hsla(label.color);
    let strikethrough = label.strikethrough.then_some(StrikethroughStyle {
        thickness: px(1.0).max(label.font_size * 0.06),
        color: Some(color),
    });
    let run = TextRun {
        len: label.content.len(),
        font: Font {
            family: label.font_family.clone(),
            weight: FontWeight(label.weight),
            style: if label.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            features: FontFeatures::default(),
            fallbacks: None,
        },
        color,
        background_color: None,
        underline: None,
        strikethrough,
    };
    let Ok(lines) = window.text_system().shape_text(
        label.content.clone(),
        label.font_size,
        &[run],
        Some(wrap),
        None,
    ) else {
        return;
    };
    let align = label.align.gpui();
    window.paint_layer(box_bounds, |window| {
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
            image: None,
            label: None,
            outline: None,
        }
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
    fn grid_coarsens_until_lines_are_at_least_16px_and_keeps_world_zero() {
        let lattice = grid_lattice(
            CanvasGrid {
                step: px(8.0),
                origin: point(px(0.0), px(0.0)),
            },
            size(px(160.0), px(16.0)),
        )
        .unwrap();
        assert!((lattice.minor - 16.0).abs() < 0.01);
        assert_eq!(lattice.x0, 0);
        assert_eq!(lattice.x1, 10);
        assert_eq!(0_i64.rem_euclid(MAJOR_EVERY), 0);
    }

    #[test]
    fn grid_index_zero_stays_on_the_world_origin_when_the_view_is_shifted() {
        let lattice = grid_lattice(
            CanvasGrid {
                step: px(20.0),
                origin: point(px(40.0), px(10.0)),
            },
            size(px(100.0), px(40.0)),
        )
        .unwrap();
        assert!((lattice.minor - 20.0).abs() < 0.01);
        assert_eq!(lattice.x0, -2);
        assert!((40.0 + lattice.x0 as f32 * lattice.minor).abs() < 0.01);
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
}
