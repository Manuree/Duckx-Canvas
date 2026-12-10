//! Redesigned Node System UI (DESIGN.md §6.4, §9.2; PRODUCT.md §4):
//! `NodeCard`, `NodeField`, `NodeItem`, `SocketStack`, `NodeSocketOverlay`, `SocketPicker`,
//! `WirePreview`, and `DrivenBadge`.

use std::rc::Rc;

pub use crate::node_card::{NodeCard, NodeFlowState};
pub use crate::node_fields::{
    NodeBool, NodeBoolStyle, NodeButton, NodeColor, NodeCustom, NodeDisplay, NodeDivider,
    NodeDropdown, NodeField, NodeFieldLayout, NodeFileFilter, NodeFilePath, NodeFloat,
    NodeFloatPresentation, NodeInt, NodeItem, NodeMatrix, NodePreview, NodeProgress, NodeRange,
    NodeRow, NodeSection, NodeSegmented, NodeStatus, NodeStatusKind, NodeString, NodeVector,
    clamp_range_max, clamp_range_min,
};

use gpui::prelude::*;
use gpui::{
    App, Bounds, IntoElement, MouseButton, ParentElement, PathBuilder, Pixels, Point, RenderOnce,
    SharedString, Size, Styled, Window, canvas, div, point, px, size,
};
use gpui_duckx_primitives::{
    Badge, Frame, Icon, Row, SurfaceKind, Text, Tooltip, resolve_theme, to_hsla,
};
use gpui_duckx_theme::{Color, Density, Elevation, FrameTier, Theme, layout};

/// Zoom threshold below which [`NodeCard`](crate::node_card::NodeCard) collapses its body
/// to keep dense zoomed-out graphs readable while preserving socket connectors.
pub const NODE_COLLAPSED_ZOOM_THRESHOLD: f32 = 0.35;

/// Minimum pointer drag distance (in pixels) before a wire-cutting gesture becomes a slash line
/// instead of a point click.
pub const WIRE_CUT_MIN_SLASH_PX: f32 = 4.0;

/// Distance threshold (in pixels) for pointer hover / click hit-testing against a Bézier wire.
pub const WIRE_HIT_TOLERANCE_PX: f32 = 8.0;

/// Outcome of clicking a target node or canvas object while carrying a wire in [`NodeConnectFlow`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeFlowTargetAction {
    /// Flow was not in [`NodeConnectFlow::CarryingWire`].
    NotCarrying,
    /// Clicked the source node itself; wire carry was cancelled back to [`NodeConnectFlow::Idle`].
    CancelledSameSource,
    /// Target object has no exposed input sockets; caller can surface a warning toast.
    NoInputs,
    /// Transitioned to [`NodeConnectFlow::PickingInput`] for the clicked target.
    OpenedInputPicker,
}

/// Canonical Click–Carry–Click node wiring state machine (`PickingOutput` → `CarryingWire` →
/// `PickingInput`), parameterized over the caller's node/object ID type.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum NodeConnectFlow<Id> {
    #[default]
    Idle,
    PickingOutput {
        source: Id,
    },
    CarryingWire {
        source: Id,
        out_key: SharedString,
        out_label: SharedString,
        ty: SocketTypeUi,
        cursor: Point<Pixels>,
    },
    PickingInput {
        source: Id,
        out_key: SharedString,
        out_label: SharedString,
        ty: SocketTypeUi,
        target: Id,
    },
}

impl<Id: Copy + Eq> NodeConnectFlow<Id> {
    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    pub fn is_carrying(&self) -> bool {
        matches!(self, Self::CarryingWire { .. })
    }

    pub fn cancel(&mut self) -> bool {
        if self.is_idle() {
            false
        } else {
            *self = Self::Idle;
            true
        }
    }

    pub fn open_output(&mut self, source: Id) {
        *self = Self::PickingOutput { source };
    }

    pub fn toggle_output(&mut self, source: Id) {
        if matches!(self, Self::PickingOutput { source: s } if *s == source) {
            *self = Self::Idle;
        } else {
            *self = Self::PickingOutput { source };
        }
    }

    pub fn start_carrying(
        &mut self,
        source: Id,
        out_key: impl Into<SharedString>,
        out_label: impl Into<SharedString>,
        ty: SocketTypeUi,
        cursor: Point<Pixels>,
    ) {
        *self = Self::CarryingWire {
            source,
            out_key: out_key.into(),
            out_label: out_label.into(),
            ty,
            cursor,
        };
    }

    pub fn update_cursor(&mut self, cursor: Point<Pixels>) -> bool {
        if let Self::CarryingWire { cursor: cur, .. } = self
            && *cur != cursor
        {
            *cur = cursor;
            true
        } else {
            false
        }
    }

    pub fn click_target(&mut self, target: Id, target_has_inputs: bool) -> NodeFlowTargetAction {
        let Self::CarryingWire {
            source,
            out_key,
            out_label,
            ty,
            ..
        } = self.clone()
        else {
            return NodeFlowTargetAction::NotCarrying;
        };
        if target == source {
            *self = Self::Idle;
            return NodeFlowTargetAction::CancelledSameSource;
        }
        if !target_has_inputs {
            return NodeFlowTargetAction::NoInputs;
        }
        *self = Self::PickingInput {
            source,
            out_key,
            out_label,
            ty,
            target,
        };
        NodeFlowTargetAction::OpenedInputPicker
    }

    /// Returns `(source, out_key, ty)` while carrying a wire or picking an input socket.
    pub fn pending_source(&self) -> Option<(Id, &SharedString, SocketTypeUi)> {
        match self {
            Self::CarryingWire {
                source,
                out_key,
                ty,
                ..
            }
            | Self::PickingInput {
                source,
                out_key,
                ty,
                ..
            } => Some((*source, out_key, *ty)),
            Self::Idle | Self::PickingOutput { .. } => None,
        }
    }

    /// Resolves the visual [`NodeFlowState`] for `id` during active wire picking.
    pub fn node_flow_state(
        &self,
        id: Id,
        has_inputs: bool,
        theme: &Theme,
    ) -> crate::node_card::NodeFlowState {
        match self {
            Self::PickingOutput { source } if *source == id => NodeFlowState::PickingOutput,
            Self::CarryingWire { source, ty, .. } => {
                if *source == id {
                    NodeFlowState::WireSource(ty.color(theme))
                } else if has_inputs {
                    NodeFlowState::TargetCandidate
                } else {
                    NodeFlowState::Idle
                }
            }
            Self::PickingInput {
                source, target, ty, ..
            } => {
                if *target == id {
                    NodeFlowState::PickingInput(ty.color(theme))
                } else if *source == id {
                    NodeFlowState::WireSource(ty.color(theme))
                } else {
                    NodeFlowState::Idle
                }
            }
            _ => NodeFlowState::Idle,
        }
    }

    /// Resets to [`NodeConnectFlow::Idle`] if any referenced object no longer exists.
    pub fn retain_valid(&mut self, exists: impl Fn(Id) -> bool) -> bool {
        let invalid = match self {
            Self::Idle => false,
            Self::PickingOutput { source } | Self::CarryingWire { source, .. } => !exists(*source),
            Self::PickingInput { source, target, .. } => !exists(*source) || !exists(*target),
        };
        if invalid {
            *self = Self::Idle;
        }
        invalid
    }
}

/// Active wire-cutting slash line in stage-local coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeWireCut {
    pub start: Point<Pixels>,
    pub current: Point<Pixels>,
}

impl NodeWireCut {
    pub fn new(start: Point<Pixels>) -> Self {
        Self {
            start,
            current: start,
        }
    }

    pub fn update(&mut self, current: Point<Pixels>) -> bool {
        if self.current != current {
            self.current = current;
            true
        } else {
            false
        }
    }

    /// Returns `true` once the drag distance reaches [`WIRE_CUT_MIN_SLASH_PX`].
    pub fn is_slash(&self) -> bool {
        let dx = (self.current.x - self.start.x).as_f32();
        let dy = (self.current.y - self.start.y).as_f32();
        dx * dx + dy * dy >= WIRE_CUT_MIN_SLASH_PX * WIRE_CUT_MIN_SLASH_PX
    }

    /// Returns `(start, current)` only when the cut gesture is long enough to render as a slash.
    pub fn preview_segment(&self) -> Option<(Point<Pixels>, Point<Pixels>)> {
        self.is_slash().then_some((self.start, self.current))
    }

    /// Returns `true` when the active slash segment intersects the cubic Bézier wire `(from -> to)`.
    pub fn hits_wire(&self, from: Point<Pixels>, to: Point<Pixels>) -> bool {
        self.preview_segment()
            .is_some_and(|(cs, ce)| wire_intersects_segment(from, to, cs, ce))
    }
}

/// Computes stage-local origin `(left, top)` for a [`SocketPicker`] anchored beside `obj_bounds`,
/// flipping to the left side if placing it on the right overflows `stage_size.width - 12px`.
pub fn socket_picker_position(
    obj_bounds: Bounds<Pixels>,
    stage_size: Size<Pixels>,
    picker_width: Pixels,
    picker_height: Pixels,
    top_inset: Pixels,
) -> Point<Pixels> {
    let pw = picker_width.as_f32();
    let ph = picker_height.as_f32();
    let sw = stage_size.width.as_f32();
    let sh = stage_size.height.as_f32();
    let min_top = top_inset.as_f32();
    let gap = 14.0;
    let margin = 12.0;

    let left = if obj_bounds.right().as_f32() + gap + pw > sw - margin {
        (obj_bounds.left().as_f32() - pw - gap).max(margin)
    } else {
        obj_bounds.right().as_f32() + gap
    };
    let max_top = (sh - ph - margin).max(min_top);
    let top = (obj_bounds.top().as_f32() - margin).clamp(min_top, max_top);
    point(px(left), px(top))
}

/// Places a [`SocketPicker`] with its top-left on `cursor`, then clamps it inside `safe_bounds`
/// the same way a follow [`ObjectBar`] stays on screen.
pub fn socket_picker_at_cursor(
    cursor: Point<Pixels>,
    picker_size: Size<Pixels>,
    safe_bounds: Bounds<Pixels>,
) -> Point<Pixels> {
    let min_x = safe_bounds.left();
    let max_x = (safe_bounds.right() - picker_size.width).max(min_x);
    let min_y = safe_bounds.top();
    let max_y = (safe_bounds.bottom() - picker_size.height).max(min_y);
    point(
        cursor.x.clamp(min_x, max_x).round(),
        cursor.y.clamp(min_y, max_y).round(),
    )
}

/// Outer height of a [`SocketPicker`] frame for `row_count` socket rows.
pub fn socket_picker_height(row_count: usize, theme: &Theme, density: Density) -> Pixels {
    let sizes = theme.control_sizes(density);
    let pad = theme.frame.padding(FrameTier::Medium);
    let gap = theme.frame.gap(FrameTier::Medium);
    let rows = row_count.max(1) as f32;
    let gaps = (rows - 1.0).max(0.0) * gap;
    px(pad * 2.0 + rows * sizes.list_row + gaps)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SocketTypeUi {
    Number,
    Text,
    Color,
    Image,
    Vec2,
    Bool,
    Path,
    Style,
    Object,
}

impl SocketTypeUi {
    pub const ALL: [SocketTypeUi; 9] = [
        SocketTypeUi::Number,
        SocketTypeUi::Text,
        SocketTypeUi::Color,
        SocketTypeUi::Image,
        SocketTypeUi::Vec2,
        SocketTypeUi::Bool,
        SocketTypeUi::Path,
        SocketTypeUi::Style,
        SocketTypeUi::Object,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SocketTypeUi::Number => "Number",
            SocketTypeUi::Text => "Text",
            SocketTypeUi::Color => "Color",
            SocketTypeUi::Image => "Image",
            SocketTypeUi::Vec2 => "Vec2",
            SocketTypeUi::Bool => "Bool",
            SocketTypeUi::Path => "Path",
            SocketTypeUi::Style => "Style",
            SocketTypeUi::Object => "Object",
        }
    }

    pub fn color(self, theme: &Theme) -> Color {
        match self {
            SocketTypeUi::Number => theme.node.socket.number,
            SocketTypeUi::Text => theme.node.socket.text,
            SocketTypeUi::Color => theme.node.socket.color,
            SocketTypeUi::Image => theme.node.socket.image,
            SocketTypeUi::Vec2 => theme.node.socket.vec2,
            SocketTypeUi::Bool => theme.node.socket.bool,
            SocketTypeUi::Path | SocketTypeUi::Object => theme.node.socket.path,
            SocketTypeUi::Style => theme.node.socket.style,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketDirectionUi {
    Input,
    Output,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocketDefUi {
    pub key: SharedString,
    pub label: SharedString,
    pub ty: SocketTypeUi,
    pub dir: SocketDirectionUi,
    pub multi: bool,
    pub compatible: bool,
    pub connected: bool,
    /// Extra type this socket accepts on top of [`Self::ty`].
    pub also_accepts: Option<SocketTypeUi>,
}

impl SocketDefUi {
    pub fn input(
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        ty: SocketTypeUi,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            ty,
            dir: SocketDirectionUi::Input,
            multi: false,
            compatible: true,
            connected: false,
            also_accepts: None,
        }
    }

    pub fn output(
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        ty: SocketTypeUi,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            ty,
            dir: SocketDirectionUi::Output,
            multi: false,
            compatible: true,
            connected: false,
            also_accepts: None,
        }
    }

    pub fn multi(mut self, multi: bool) -> Self {
        self.multi = multi;
        self
    }

    pub fn compatible(mut self, compatible: bool) -> Self {
        self.compatible = compatible;
        self
    }

    pub fn connected(mut self, connected: bool) -> Self {
        self.connected = connected;
        self
    }

    /// Marks a second type this socket can take, such as an image on a number mask input.
    pub fn also_accepts(mut self, ty: SocketTypeUi) -> Self {
        self.also_accepts = Some(ty);
        self
    }

    pub fn accepts(&self, ty: SocketTypeUi) -> bool {
        self.ty == ty || self.also_accepts == Some(ty)
    }

    pub fn type_label(&self) -> String {
        match self.also_accepts {
            Some(extra) => format!("{}, {}", self.ty.label(), extra.label()),
            None => self.ty.label().to_string(),
        }
    }
}

/// Returns the outer size of a connected socket stack for `stack_width`, or `None` when `count == 0`.
pub fn socket_stack_size_with_width(count: usize, stack_width: f32) -> Option<Size<Pixels>> {
    if count == 0 {
        None
    } else {
        let w = stack_width.max(3.0);
        Some(size(
            px(w),
            px(layout::socket_stack_height_for_width(count, w)),
        ))
    }
}

/// Returns the outer size (`11px` wide) of a connected socket stack, or `None` when `count == 0`.
pub fn socket_stack_size(count: usize) -> Option<Size<Pixels>> {
    socket_stack_size_with_width(count, layout::SOCKET_STACK_WIDTH)
}

/// Computes the bounding box of a connected [`SocketStack`] with `stack_width` anchored on an
/// object's bounding box: center-left for inputs, center-right for outputs.
pub fn socket_stack_bounds_with_width(
    object_bounds: Bounds<Pixels>,
    side: SocketDirectionUi,
    count: usize,
    stack_width: f32,
) -> Option<Bounds<Pixels>> {
    let sz = socket_stack_size_with_width(count, stack_width)?;
    let anchor_x = match side {
        SocketDirectionUi::Input => object_bounds.left(),
        SocketDirectionUi::Output => object_bounds.right(),
    };
    let anchor_y = object_bounds.top() + object_bounds.size.height * 0.5;
    Some(Bounds::new(
        point(anchor_x - sz.width * 0.5, anchor_y - sz.height * 0.5),
        sz,
    ))
}

/// Computes the bounding box of a connected [`SocketStack`] anchored on an object's bounding box:
/// center-left for inputs, center-right for outputs. Returns `None` when `count == 0`.
pub fn socket_stack_bounds(
    object_bounds: Bounds<Pixels>,
    side: SocketDirectionUi,
    count: usize,
) -> Option<Bounds<Pixels>> {
    socket_stack_bounds_with_width(object_bounds, side, count, layout::SOCKET_STACK_WIDTH)
}

/// Computes the wire endpoint position for slot `index` inside a connected [`SocketStack`] with `stack_width`:
/// outer left edge for inputs, outer right edge for outputs, centered vertically on the slot.
pub fn socket_wire_anchor_with_width(
    object_bounds: Bounds<Pixels>,
    side: SocketDirectionUi,
    count: usize,
    index: usize,
    stack_width: f32,
) -> Option<Point<Pixels>> {
    if count == 0 || index >= count {
        return None;
    }
    let w = stack_width.max(3.0);
    let sb = socket_stack_bounds_with_width(object_bounds, side, count, w)?;
    let x = match side {
        SocketDirectionUi::Input => sb.left(),
        SocketDirectionUi::Output => sb.right(),
    };
    let slot_h = layout::socket_stack_slot_height(w);
    let y = sb.top() + px(layout::SOCKET_STACK_BORDER + (index as f32 + 0.5) * slot_h);
    Some(point(x, y))
}

/// Computes the wire endpoint position for slot `index` inside a connected [`SocketStack`]:
/// outer left edge for inputs, outer right edge for outputs, centered vertically on the slot.
pub fn socket_wire_anchor(
    object_bounds: Bounds<Pixels>,
    side: SocketDirectionUi,
    count: usize,
    index: usize,
) -> Option<Point<Pixels>> {
    socket_wire_anchor_with_width(
        object_bounds,
        side,
        count,
        index,
        layout::SOCKET_STACK_WIDTH,
    )
}

/// Finds a connected socket on `side` by `key` and returns its wire endpoint in `object_bounds`
/// for a stack of width `stack_width`.
pub fn socket_wire_anchor_by_key_with_width(
    object_bounds: Bounds<Pixels>,
    side: SocketDirectionUi,
    sockets: &[SocketDefUi],
    key: &str,
    stack_width: f32,
) -> Option<Point<Pixels>> {
    let mut count = 0usize;
    let mut matched_index = None;
    for sock in sockets.iter().filter(|s| s.dir == side && s.connected) {
        if matched_index.is_none() && sock.key.as_ref() == key {
            matched_index = Some(count);
        }
        count += 1;
    }
    let index = matched_index?;
    socket_wire_anchor_with_width(object_bounds, side, count, index, stack_width)
}

/// Finds a connected socket on `side` by `key` and returns its wire endpoint in `object_bounds`.
pub fn socket_wire_anchor_by_key(
    object_bounds: Bounds<Pixels>,
    side: SocketDirectionUi,
    sockets: &[SocketDefUi],
    key: &str,
) -> Option<Point<Pixels>> {
    socket_wire_anchor_by_key_with_width(
        object_bounds,
        side,
        sockets,
        key,
        layout::SOCKET_STACK_WIDTH,
    )
}

/// Computes cubic Bézier control points `(c1, c2)` matching [`WirePreview`] curvature.
pub fn wire_bezier_controls(
    from: Point<Pixels>,
    to: Point<Pixels>,
) -> (Point<Pixels>, Point<Pixels>) {
    let span_x = (to.x - from.x).as_f32();
    let span_y = (to.y - from.y).as_f32().abs();
    let dx = if span_x >= 0.0 {
        (span_x * 0.5).max(span_y.min(48.0) * 0.5)
    } else {
        (span_x.abs() * 0.5).max(48.0)
    };
    (point(from.x + px(dx), from.y), point(to.x - px(dx), to.y))
}

/// Evaluates the cubic Bézier [`WirePreview`] curve at `t` in `0.0..=1.0`.
pub fn wire_bezier_point(from: Point<Pixels>, to: Point<Pixels>, t: f32) -> Point<Pixels> {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - t;
    let (c1, c2) = wire_bezier_controls(from, to);
    let uu = u * u;
    let tt = t * t;
    let w0 = uu * u;
    let w1 = 3.0 * uu * t;
    let w2 = 3.0 * u * tt;
    let w3 = tt * t;
    point(
        px(w0 * from.x.as_f32() + w1 * c1.x.as_f32() + w2 * c2.x.as_f32() + w3 * to.x.as_f32()),
        px(w0 * from.y.as_f32() + w1 * c1.y.as_f32() + w2 * c2.y.as_f32() + w3 * to.y.as_f32()),
    )
}

fn point_to_segment_dist_sq(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len_sq = vx * vx + vy * vy;
    let proj = if len_sq <= 1e-6 {
        0.0
    } else {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    };
    let dx = px - (ax + proj * vx);
    let dy = py - (ay + proj * vy);
    dx * dx + dy * dy
}

fn orient_2d(ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> f32 {
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

fn on_segment_2d(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> bool {
    px >= ax.min(bx) - 1e-3
        && px <= ax.max(bx) + 1e-3
        && py >= ay.min(by) - 1e-3
        && py <= ay.max(by) + 1e-3
}

fn segments_intersect_2d(a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)) -> bool {
    let (ax, ay) = a;
    let (bx, by) = b;
    let (cx, cy) = c;
    let (dx, dy) = d;
    let o1 = orient_2d(ax, ay, bx, by, cx, cy);
    let o2 = orient_2d(ax, ay, bx, by, dx, dy);
    let o3 = orient_2d(cx, cy, dx, dy, ax, ay);
    let o4 = orient_2d(cx, cy, dx, dy, bx, by);
    const EPS: f32 = 1e-4;
    if ((o1 > EPS && o2 < -EPS) || (o1 < -EPS && o2 > EPS))
        && ((o3 > EPS && o4 < -EPS) || (o3 < -EPS && o4 > EPS))
    {
        return true;
    }
    (o1.abs() <= EPS && on_segment_2d(ax, ay, bx, by, cx, cy))
        || (o2.abs() <= EPS && on_segment_2d(ax, ay, bx, by, dx, dy))
        || (o3.abs() <= EPS && on_segment_2d(cx, cy, dx, dy, ax, ay))
        || (o4.abs() <= EPS && on_segment_2d(cx, cy, dx, dy, bx, by))
}

const WIRE_SAMPLE_STEPS: usize = 24;

/// Returns `true` when `cursor` lies within `tolerance` pixels of the cubic Bézier wire `(from -> to)`.
pub fn wire_hit_test(
    from: Point<Pixels>,
    to: Point<Pixels>,
    cursor: Point<Pixels>,
    tolerance: Pixels,
) -> bool {
    let tol = tolerance.as_f32().max(0.0);
    let tol_sq = tol * tol;
    let cx = cursor.x.as_f32();
    let cy = cursor.y.as_f32();
    let mut prev = wire_bezier_point(from, to, 0.0);
    for i in 1..=WIRE_SAMPLE_STEPS {
        let next = wire_bezier_point(from, to, i as f32 / WIRE_SAMPLE_STEPS as f32);
        if point_to_segment_dist_sq(
            cx,
            cy,
            prev.x.as_f32(),
            prev.y.as_f32(),
            next.x.as_f32(),
            next.y.as_f32(),
        ) <= tol_sq
        {
            return true;
        }
        prev = next;
    }
    false
}

/// Returns `true` when the line segment `(cut_start -> cut_end)` intersects the cubic Bézier wire `(from -> to)`.
pub fn wire_intersects_segment(
    from: Point<Pixels>,
    to: Point<Pixels>,
    cut_start: Point<Pixels>,
    cut_end: Point<Pixels>,
) -> bool {
    let cx = cut_start.x.as_f32();
    let cy = cut_start.y.as_f32();
    let dx = cut_end.x.as_f32();
    let dy = cut_end.y.as_f32();
    let seg_len_sq = (dx - cx) * (dx - cx) + (dy - cy) * (dy - cy);
    if seg_len_sq < 1e-3 {
        return false;
    }
    let mut prev = wire_bezier_point(from, to, 0.0);
    for i in 1..=WIRE_SAMPLE_STEPS {
        let next = wire_bezier_point(from, to, i as f32 / WIRE_SAMPLE_STEPS as f32);
        if segments_intersect_2d(
            (prev.x.as_f32(), prev.y.as_f32()),
            (next.x.as_f32(), next.y.as_f32()),
            (cx, cy),
            (dx, dy),
        ) {
            return true;
        }
        prev = next;
    }
    false
}

type PickSocketCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type PickSocketPointCallback = Rc<dyn Fn(SharedString, Point<Pixels>, &mut Window, &mut App)>;
type OverlaySocketCallback = Rc<dyn Fn(SocketDirectionUi, SharedString, &mut Window, &mut App)>;
type OverlaySocketPointCallback =
    Rc<dyn Fn(SocketDirectionUi, SharedString, Point<Pixels>, &mut Window, &mut App)>;

/// Vertical stack of connected sockets anchored on an object's bounding box (`DESIGN.md` §9.2).
///
/// Renders `11px` wide with `theme.frame.radius_min` corners and grows vertically by the number
/// of connected sockets on `side`; renders nothing when zero sockets are connected.
#[derive(IntoElement)]
pub struct SocketStack {
    id: SharedString,
    side: SocketDirectionUi,
    sockets: Vec<SocketDefUi>,
    active_key: Option<SharedString>,
    on_socket_click: Option<PickSocketCallback>,
    on_socket_down: Option<PickSocketPointCallback>,
    on_socket_up: Option<PickSocketCallback>,
    on_socket_right_click: Option<PickSocketCallback>,
    zoom: f32,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl SocketStack {
    pub fn new(
        id: impl Into<SharedString>,
        side: SocketDirectionUi,
        sockets: Vec<SocketDefUi>,
    ) -> Self {
        Self {
            id: id.into(),
            side,
            sockets,
            active_key: None,
            on_socket_click: None,
            on_socket_down: None,
            on_socket_up: None,
            on_socket_right_click: None,
            zoom: 1.0,
            theme: None,
            density: None,
        }
    }

    pub fn input(id: impl Into<SharedString>, sockets: Vec<SocketDefUi>) -> Self {
        Self::new(id, SocketDirectionUi::Input, sockets)
    }

    pub fn output(id: impl Into<SharedString>, sockets: Vec<SocketDefUi>) -> Self {
        Self::new(id, SocketDirectionUi::Output, sockets)
    }

    pub fn active_key(mut self, key: Option<SharedString>) -> Self {
        self.active_key = key;
        self
    }

    pub fn on_socket_click(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_click = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_down(
        mut self,
        cb: impl Fn(SharedString, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_down = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_up(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_up = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_right_click(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_right_click = Some(Rc::new(cb));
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

    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    pub fn connected_sockets(&self) -> Vec<&SocketDefUi> {
        self.sockets
            .iter()
            .filter(|s| s.dir == self.side && s.connected)
            .collect()
    }

    pub fn is_visible(&self) -> bool {
        self.sockets
            .iter()
            .any(|s| s.dir == self.side && s.connected)
    }
}

impl RenderOnce for SocketStack {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let visible: Vec<SocketDefUi> = self
            .sockets
            .into_iter()
            .filter(|s| s.dir == self.side && s.connected)
            .collect();
        let count = visible.len();
        if count == 0 {
            return div();
        }

        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let z = self.zoom.clamp(0.1, 8.0);
        let theme = if (z - 1.0).abs() > 1e-4 {
            theme.scaled(z)
        } else {
            theme
        };
        let outer_r = theme.frame.radius_min;
        let border_w = layout::SOCKET_STACK_BORDER;
        let inner_r = (outer_r - border_w).max(0.0);
        let total_w = theme.node.socket_stack.width.max(3.0);
        let slot_h = layout::socket_stack_slot_height(total_w);
        let total_h = layout::socket_stack_height_for_width(count, total_w);

        let mut stack = div()
            .w(px(total_w))
            .h(px(total_h))
            .flex()
            .flex_col()
            .rounded(px(outer_r))
            .border(px(border_w))
            .border_color(to_hsla(theme.node.socket_stack.border))
            .bg(to_hsla(theme.node.socket_stack.bg))
            .block_mouse_except_scroll();

        for (ix, sock) in visible.into_iter().enumerate() {
            let is_first = ix == 0;
            let is_last = ix + 1 == count;
            let is_active = self.active_key.as_ref().is_some_and(|k| k == &sock.key);
            let fill_color = sock.ty.color(&theme);
            let hover_color = to_hsla(fill_color.mix(Color::WHITE, 0.16));
            let key_down = sock.key.clone();
            let key_up = sock.key.clone();
            let key_rc = sock.key.clone();
            let click_cb = self.on_socket_click.clone();
            let down_cb = self.on_socket_down.clone();
            let has_left_down = click_cb.is_some() || down_cb.is_some();
            let tip_type = SharedString::from(sock.type_label());
            let tip_label = sock.label;
            let tip_theme = theme.clone();

            let slot = div()
                .id(SharedString::from(format!("{}-slot-{}", self.id, sock.key)))
                .w_full()
                .h(px(slot_h))
                .bg(to_hsla(fill_color))
                .hover(move |s| s.bg(hover_color))
                .when(is_first, |d| {
                    d.rounded_tl(px(inner_r)).rounded_tr(px(inner_r))
                })
                .when(is_last, |d| {
                    d.rounded_bl(px(inner_r)).rounded_br(px(inner_r))
                })
                .when(is_active, |d| {
                    d.border_1()
                        .border_color(to_hsla(theme.node.socket_stack.active_border))
                })
                .tooltip(move |_, cx| {
                    Tooltip::new(tip_label.clone())
                        .description(tip_type.clone())
                        .theme(tip_theme.clone())
                        .density(density)
                        .into_view(cx)
                })
                .when(has_left_down, |el| {
                    el.cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |ev, w, cx| {
                            cx.stop_propagation();
                            if let Some(ref f) = down_cb {
                                f(key_down.clone(), ev.position, w, cx);
                            }
                            if let Some(ref f) = click_cb {
                                f(key_down.clone(), w, cx);
                            }
                        })
                })
                .when_some(self.on_socket_up.clone(), |el, cb| {
                    el.on_mouse_up(MouseButton::Left, move |_, w, cx| {
                        cx.stop_propagation();
                        cb(key_up.clone(), w, cx);
                    })
                })
                .when_some(self.on_socket_right_click.clone(), |el, cb| {
                    el.cursor_pointer()
                        .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                            cx.stop_propagation();
                            cb(key_rc.clone(), w, cx);
                        })
                });

            stack = stack.child(slot);
        }

        stack
    }
}

#[derive(Clone, Copy)]
enum NodeOverlayGeometry {
    Local { width: Pixels, height: Pixels },
    Bounds(Bounds<Pixels>),
    Attached,
}

/// Bounding-box overlay mounting center-left input and center-right output [`SocketStack`]s
/// for any canvas object (`DESIGN.md` §9.2).
#[derive(IntoElement)]
pub struct NodeSocketOverlay {
    id: SharedString,
    geometry: NodeOverlayGeometry,
    sockets: Vec<SocketDefUi>,
    active_input: Option<SharedString>,
    active_output: Option<SharedString>,
    on_socket_click: Option<OverlaySocketCallback>,
    on_socket_down: Option<OverlaySocketPointCallback>,
    on_socket_up: Option<OverlaySocketCallback>,
    on_socket_right_click: Option<OverlaySocketCallback>,
    zoom: f32,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl NodeSocketOverlay {
    /// Creates an overlay sized to a local `width × height` object bounding box `(0, 0, w, h)`.
    pub fn new(
        id: impl Into<SharedString>,
        width: Pixels,
        height: Pixels,
        sockets: Vec<SocketDefUi>,
    ) -> Self {
        Self {
            id: id.into(),
            geometry: NodeOverlayGeometry::Local { width, height },
            sockets,
            active_input: None,
            active_output: None,
            on_socket_click: None,
            on_socket_down: None,
            on_socket_up: None,
            on_socket_right_click: None,
            zoom: 1.0,
            theme: None,
            density: None,
        }
    }

    /// Creates a full-layer overlay positioning stacks at `bounds` in layer coordinates.
    pub fn from_bounds(
        id: impl Into<SharedString>,
        bounds: Bounds<Pixels>,
        sockets: Vec<SocketDefUi>,
    ) -> Self {
        Self {
            id: id.into(),
            geometry: NodeOverlayGeometry::Bounds(bounds),
            sockets,
            active_input: None,
            active_output: None,
            on_socket_click: None,
            on_socket_down: None,
            on_socket_up: None,
            on_socket_right_click: None,
            zoom: 1.0,
            theme: None,
            density: None,
        }
    }

    /// Attaches stacks directly to the center-left and center-right edges of any `relative()` parent
    /// without precomputed dimensions.
    pub fn attached(id: impl Into<SharedString>, sockets: Vec<SocketDefUi>) -> Self {
        Self {
            id: id.into(),
            geometry: NodeOverlayGeometry::Attached,
            sockets,
            active_input: None,
            active_output: None,
            on_socket_click: None,
            on_socket_down: None,
            on_socket_up: None,
            on_socket_right_click: None,
            zoom: 1.0,
            theme: None,
            density: None,
        }
    }

    pub fn active_input(mut self, key: Option<SharedString>) -> Self {
        self.active_input = key;
        self
    }

    pub fn active_output(mut self, key: Option<SharedString>) -> Self {
        self.active_output = key;
        self
    }

    pub fn on_socket_click(
        mut self,
        cb: impl Fn(SocketDirectionUi, SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_click = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_down(
        mut self,
        cb: impl Fn(SocketDirectionUi, SharedString, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_down = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_up(
        mut self,
        cb: impl Fn(SocketDirectionUi, SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_up = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_right_click(
        mut self,
        cb: impl Fn(SocketDirectionUi, SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_right_click = Some(Rc::new(cb));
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

    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }
}

impl RenderOnce for NodeSocketOverlay {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let z = self.zoom.clamp(0.1, 8.0);
        let theme = if (z - 1.0).abs() > 1e-4 {
            theme.scaled(z)
        } else {
            theme
        };
        let stack_w = theme.node.socket_stack.width.max(3.0);

        let mut connected_inputs = Vec::new();
        let mut connected_outputs = Vec::new();
        for sock in self.sockets {
            if !sock.connected {
                continue;
            }
            match sock.dir {
                SocketDirectionUi::Input => connected_inputs.push(sock),
                SocketDirectionUi::Output => connected_outputs.push(sock),
            }
        }

        let build_stack = |side: SocketDirectionUi,
                           stack_sockets: Vec<SocketDefUi>,
                           active_key: Option<SharedString>,
                           suffix: &str| {
            if stack_sockets.is_empty() {
                return None;
            }
            let mut stack = SocketStack::new(
                SharedString::from(format!("{}-{suffix}", self.id)),
                side,
                stack_sockets,
            )
            .active_key(active_key)
            .theme(theme.clone())
            .density(density);

            if let Some(cb) = self.on_socket_click.clone() {
                stack = stack.on_socket_click(move |key, w, cx| cb(side, key, w, cx));
            }
            if let Some(cb) = self.on_socket_down.clone() {
                stack = stack.on_socket_down(move |key, pos, w, cx| cb(side, key, pos, w, cx));
            }
            if let Some(cb) = self.on_socket_up.clone() {
                stack = stack.on_socket_up(move |key, w, cx| cb(side, key, w, cx));
            }
            if let Some(cb) = self.on_socket_right_click.clone() {
                stack = stack.on_socket_right_click(move |key, w, cx| cb(side, key, w, cx));
            }
            Some(stack)
        };

        match self.geometry {
            NodeOverlayGeometry::Attached => {
                let mut root = div().absolute().inset_0();
                if let Some(stack) = build_stack(
                    SocketDirectionUi::Input,
                    connected_inputs,
                    self.active_input,
                    "in",
                ) {
                    root = root.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(-stack_w * 0.5))
                            .flex()
                            .items_center()
                            .child(stack),
                    );
                }
                if let Some(stack) = build_stack(
                    SocketDirectionUi::Output,
                    connected_outputs,
                    self.active_output,
                    "out",
                ) {
                    root = root.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right(px(-stack_w * 0.5))
                            .flex()
                            .items_center()
                            .child(stack),
                    );
                }
                root
            }
            NodeOverlayGeometry::Local { width, height } => {
                let bounds = Bounds::new(point(px(0.0), px(0.0)), size(width, height));
                let mut root = div().relative().w(width).h(height);
                if let Some(sb) = socket_stack_bounds_with_width(
                    bounds,
                    SocketDirectionUi::Input,
                    connected_inputs.len(),
                    stack_w,
                ) && let Some(stack) = build_stack(
                    SocketDirectionUi::Input,
                    connected_inputs,
                    self.active_input,
                    "in",
                ) {
                    root = root.child(
                        div()
                            .absolute()
                            .left(sb.origin.x)
                            .top(sb.origin.y)
                            .child(stack),
                    );
                }
                if let Some(sb) = socket_stack_bounds_with_width(
                    bounds,
                    SocketDirectionUi::Output,
                    connected_outputs.len(),
                    stack_w,
                ) && let Some(stack) = build_stack(
                    SocketDirectionUi::Output,
                    connected_outputs,
                    self.active_output,
                    "out",
                ) {
                    root = root.child(
                        div()
                            .absolute()
                            .left(sb.origin.x)
                            .top(sb.origin.y)
                            .child(stack),
                    );
                }
                root
            }
            NodeOverlayGeometry::Bounds(bounds) => {
                let mut root = div().absolute().inset_0();
                if let Some(sb) = socket_stack_bounds_with_width(
                    bounds,
                    SocketDirectionUi::Input,
                    connected_inputs.len(),
                    stack_w,
                ) && let Some(stack) = build_stack(
                    SocketDirectionUi::Input,
                    connected_inputs,
                    self.active_input,
                    "in",
                ) {
                    root = root.child(
                        div()
                            .absolute()
                            .left(sb.origin.x)
                            .top(sb.origin.y)
                            .child(stack),
                    );
                }
                if let Some(sb) = socket_stack_bounds_with_width(
                    bounds,
                    SocketDirectionUi::Output,
                    connected_outputs.len(),
                    stack_w,
                ) && let Some(stack) = build_stack(
                    SocketDirectionUi::Output,
                    connected_outputs,
                    self.active_output,
                    "out",
                ) {
                    root = root.child(
                        div()
                            .absolute()
                            .left(sb.origin.x)
                            .top(sb.origin.y)
                            .child(stack),
                    );
                }
                root
            }
        }
    }
}

/// `FrameTier::Medium` floating values-only popover listing object sockets
/// (outputs or compatible inputs, DESIGN.md §9.2).
#[derive(IntoElement)]
pub struct SocketPicker {
    id: SharedString,
    sockets: Vec<SocketDefUi>,
    selected_key: Option<SharedString>,
    filter_type: Option<SocketTypeUi>,
    highlight_compatible: bool,
    width: Pixels,
    height: Option<Pixels>,
    on_pick: Option<PickSocketCallback>,
    on_pick_down: Option<PickSocketPointCallback>,
    on_pick_up: Option<PickSocketCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl SocketPicker {
    pub fn new(id: impl Into<SharedString>, sockets: Vec<SocketDefUi>) -> Self {
        Self {
            id: id.into(),
            sockets,
            selected_key: None,
            filter_type: None,
            highlight_compatible: false,
            width: px(220.0),
            height: None,
            on_pick: None,
            on_pick_down: None,
            on_pick_up: None,
            theme: None,
            density: None,
        }
    }

    pub fn selected_key(mut self, key: Option<SharedString>) -> Self {
        self.selected_key = key;
        self
    }

    pub fn filter_type(mut self, ty: Option<SocketTypeUi>) -> Self {
        self.filter_type = ty;
        self
    }

    pub fn highlight_compatible(mut self, highlight: bool) -> Self {
        self.highlight_compatible = highlight;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    pub fn on_pick(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(cb));
        self
    }

    pub fn on_pick_down(
        mut self,
        cb: impl Fn(SharedString, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pick_down = Some(Rc::new(cb));
        self
    }

    pub fn on_pick_up(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pick_up = Some(Rc::new(cb));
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

impl RenderOnce for SocketPicker {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());

        let mut frame = Frame::medium()
            .surface(SurfaceKind::Floating)
            .bordered(true)
            .elevation(Elevation::Floating)
            .width(self.width)
            .when_some(self.height, |f, h| f.height(h))
            .theme(theme.clone())
            .density(density);

        for sock in self.sockets {
            let matches_filter = self.filter_type.is_none_or(|ft| sock.accepts(ft));
            let compatible = sock.compatible && matches_filter;
            let is_selected = self.selected_key.as_ref().is_some_and(|k| k == &sock.key);
            let type_label = SharedString::from(sock.type_label());
            let dot_color = sock.ty.color(&theme);
            let key_down = sock.key.clone();
            let key_up = sock.key.clone();
            let cb = self.on_pick.clone();
            let down_cb = self.on_pick_down.clone();
            let up_cb = self.on_pick_up.clone();
            let has_left_down = cb.is_some() || down_cb.is_some();

            // Single sockets are circles (exempt from tiers); multi-input sockets are small squares.
            let dot = if sock.multi {
                div()
                    .w(px(sizes.icon_xs))
                    .h(px(sizes.icon_xs))
                    .rounded(px(theme.frame.radius_min))
                    .bg(to_hsla(dot_color))
                    .border_1()
                    .border_color(to_hsla(theme.panel.bg))
            } else {
                div()
                    .w(px(sizes.icon_xs))
                    .h(px(sizes.icon_xs))
                    .rounded_full()
                    .bg(to_hsla(dot_color))
                    .border_1()
                    .border_color(to_hsla(theme.panel.bg))
            };

            let row_bg = if is_selected {
                theme.button_active_bg()
            } else {
                Color::TRANSPARENT
            };

            let row = div()
                .id(SharedString::from(format!("{}-sock-{}", self.id, sock.key)))
                .w_full()
                .h(px(sizes.list_row))
                .px(px(sizes.inset_x_compact))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .rounded(small_r)
                .bg(to_hsla(row_bg))
                .when(is_selected, |d| {
                    d.border_1()
                        .border_color(to_hsla(theme.button.border_active))
                })
                .when(!compatible, |d| d.opacity(0.36))
                .when(compatible, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .when(self.highlight_compatible && !is_selected, |d| {
                            d.border_1().border_color(to_hsla(dot_color.opacity(0.55)))
                        })
                        .when(has_left_down, |el| {
                            el.on_mouse_down(MouseButton::Left, move |ev, w, cx| {
                                cx.stop_propagation();
                                if let Some(ref f) = down_cb {
                                    f(key_down.clone(), ev.position, w, cx);
                                }
                                if let Some(ref f) = cb {
                                    f(key_down.clone(), w, cx);
                                }
                            })
                        })
                        .when_some(up_cb, |el, f| {
                            el.on_mouse_up(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                f(key_up.clone(), w, cx);
                            })
                        })
                })
                .child(
                    Row::new()
                        .gap_small()
                        .theme(theme.clone())
                        .child(dot)
                        .child(
                            Text::new(sock.label)
                                .md()
                                .color(if is_selected {
                                    theme.button.active_fg
                                } else {
                                    theme.text.primary
                                })
                                .nowrap()
                                .theme(theme.clone()),
                        ),
                )
                .child(
                    Row::new()
                        .gap_small()
                        .theme(theme.clone())
                        .when(sock.connected, |r| {
                            r.child(
                                Icon::new("link")
                                    .size(px(sizes.icon_xs))
                                    .color(dot_color)
                                    .theme(theme.clone())
                                    .density(density),
                            )
                        })
                        .child(
                            Text::new(type_label)
                                .xs()
                                .mono()
                                .color(dot_color)
                                .nowrap()
                                .theme(theme.clone()),
                        ),
                );

            frame = frame.child(row);
        }

        div()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(frame)
    }
}

/// Cubic Bézier wire connecting two socket endpoints (`solid` or `dashed` drag preview).
#[derive(IntoElement)]
pub struct WirePreview {
    from: Point<Pixels>,
    to: Point<Pixels>,
    color: Option<Color>,
    dashed: bool,
    stroke_width: Option<f32>,
    show_endpoints: bool,
    cut_hover: bool,
    cut_slash_hit: bool,
    zoom: f32,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl WirePreview {
    pub fn new(from: Point<Pixels>, to: Point<Pixels>) -> Self {
        Self {
            from,
            to,
            color: None,
            dashed: true,
            stroke_width: None,
            show_endpoints: false,
            cut_hover: false,
            cut_slash_hit: false,
            zoom: 1.0,
            theme: None,
            density: None,
        }
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn dashed(mut self, dashed: bool) -> Self {
        self.dashed = dashed;
        self
    }

    pub fn stroke_width(mut self, width: f32) -> Self {
        self.stroke_width = Some(width);
        self
    }

    pub fn show_endpoints(mut self, show: bool) -> Self {
        self.show_endpoints = show;
        self
    }

    /// Highlights the wire in error red and places a centered `×` indicator for click-to-cut hover.
    pub fn cut_hover(mut self, hover: bool) -> Self {
        self.cut_hover = hover;
        self
    }

    /// Highlights the wire in error red when intersected by an active [`WireCutOverlay`] slash.
    pub fn cut_slash_hit(mut self, hit: bool) -> Self {
        self.cut_slash_hit = hit;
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

    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }
}

impl RenderOnce for WirePreview {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let z = if self.zoom.is_finite() {
            self.zoom.clamp(0.1, 8.0)
        } else {
            1.0
        };
        let cut_highlighted = self.cut_hover || self.cut_slash_hit;
        let wire_color = if cut_highlighted {
            theme.status.error
        } else {
            self.color.unwrap_or_else(|| {
                if self.dashed {
                    theme.node.wire_preview
                } else {
                    theme.wire()
                }
            })
        };
        let stroke_color = to_hsla(wire_color);
        let border_color = to_hsla(theme.panel.bg);
        let from = self.from;
        let to = self.to;
        let dashed = self.dashed;
        let base_width = self.stroke_width.unwrap_or(theme.node.wire_width)
            + if cut_highlighted { 1.0 } else { 0.0 };
        let width = (base_width * z).max(0.75);

        let curve = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let p0 = point(bounds.left() + from.x, bounds.top() + from.y);
                let p1 = point(bounds.left() + to.x, bounds.top() + to.y);
                let (c1, c2) = wire_bezier_controls(p0, p1);

                let mut pb = PathBuilder::stroke(px(width));
                if dashed {
                    pb = pb.dash_array(&[px((6.0 * z).max(2.0)), px((4.0 * z).max(1.5))]);
                }
                pb.move_to(p0);
                pb.cubic_bezier_to(p1, c1, c2);
                if let Ok(path) = pb.build() {
                    window.paint_path(path, stroke_color);
                }
            },
        )
        .size_full();

        let dot_r = (5.0 * z).max(2.5);
        let dot_d = dot_r * 2.0;
        let dot = |pt: Point<Pixels>| {
            div()
                .absolute()
                .left(pt.x - px(dot_r))
                .top(pt.y - px(dot_r))
                .w(px(dot_d))
                .h(px(dot_d))
                .rounded_full()
                .bg(stroke_color)
                .border_2()
                .border_color(border_color)
        };

        let mid = wire_bezier_point(self.from, self.to, 0.5);
        let icon_xs = theme.control_sizes(density).icon_xs;
        let half = icon_xs * 0.5;

        div()
            .absolute()
            .inset_0()
            .child(curve)
            .when(self.show_endpoints, |d| {
                d.child(dot(self.from)).child(dot(self.to))
            })
            .when(self.cut_hover, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(mid.x - px(half))
                        .top(mid.y - px(half))
                        .child(
                            Icon::new("x")
                                .size(px(icon_xs))
                                .color(theme.status.error)
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
            })
    }
}

/// Red dashed wire-cutting slash line + trailing `×` indicator rendered above the stage.
#[derive(IntoElement)]
pub struct WireCutOverlay {
    start: Point<Pixels>,
    end: Point<Pixels>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl WireCutOverlay {
    pub fn new(start: Point<Pixels>, end: Point<Pixels>) -> Self {
        Self {
            start,
            end,
            theme: None,
            density: None,
        }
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

impl RenderOnce for WireCutOverlay {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let cut_color = to_hsla(theme.status.error);
        let cut_start = self.start;
        let cut_end = self.end;
        let slash = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let p0 = point(bounds.left() + cut_start.x, bounds.top() + cut_start.y);
                let p1 = point(bounds.left() + cut_end.x, bounds.top() + cut_end.y);
                let mut pb = PathBuilder::stroke(px(1.5)).dash_array(&[px(4.0), px(4.0)]);
                pb.move_to(p0);
                pb.line_to(p1);
                if let Ok(path) = pb.build() {
                    window.paint_path(path, cut_color);
                }
            },
        )
        .absolute()
        .inset_0();
        let icon_xs = theme.control_sizes(density).icon_xs;
        let half = icon_xs * 0.5;
        div().absolute().inset_0().child(slash).child(
            div()
                .absolute()
                .left(cut_end.x + px(6.0))
                .top(cut_end.y - px(half))
                .child(
                    Icon::new("x")
                        .size(px(icon_xs))
                        .color(theme.status.error)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
    }
}

/// Compact badge marking a property fed by an active node connection (`DESIGN.md` §9.2).
#[derive(IntoElement)]
pub struct DrivenBadge {
    source_label: SharedString,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl DrivenBadge {
    pub fn new(source_label: impl Into<SharedString>) -> Self {
        Self {
            source_label: source_label.into(),
            theme: None,
            density: None,
        }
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

impl RenderOnce for DrivenBadge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        Badge::new(self.source_label)
            .icon("link")
            .color(theme.node.driven_fg)
            .filled(true)
            .mono()
            .theme(theme)
            .density(density)
    }
}

/// Helper to create a clean `Frame` wrapping a property section with optional `DrivenBadge`.
pub fn socket_section_placeholder(_theme: &Theme) -> SurfaceKind {
    SurfaceKind::Field
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_socket_accepts_an_image_without_dropping_number() {
        let sock = SocketDefUi::input("factor", "Factor", SocketTypeUi::Number)
            .also_accepts(SocketTypeUi::Image);
        assert!(sock.accepts(SocketTypeUi::Number));
        assert!(sock.accepts(SocketTypeUi::Image));
        assert!(!sock.accepts(SocketTypeUi::Text));
        assert_eq!(sock.type_label(), "Number, Image");
        let plain = SocketDefUi::input("amount", "Amount", SocketTypeUi::Number);
        assert!(!plain.accepts(SocketTypeUi::Image));
        assert_eq!(plain.type_label(), "Number");
    }

    #[test]
    fn unconnected_sockets_hide_stack_and_return_none_geometry() {
        let obj = Bounds::new(point(px(100.0), px(50.0)), size(px(160.0), px(180.0)));
        assert_eq!(socket_stack_size(0), None);
        assert_eq!(socket_stack_bounds(obj, SocketDirectionUi::Input, 0), None);
        assert_eq!(socket_stack_bounds(obj, SocketDirectionUi::Output, 0), None);
        assert_eq!(
            socket_wire_anchor(obj, SocketDirectionUi::Input, 0, 0),
            None
        );
        assert_eq!(
            socket_wire_anchor(obj, SocketDirectionUi::Output, 2, 2),
            None
        );

        let sockets = vec![
            SocketDefUi::input("a", "Input A", SocketTypeUi::Number),
            SocketDefUi::output("b", "Output B", SocketTypeUi::Color),
        ];
        assert!(!SocketStack::input("t-in", sockets.clone()).is_visible());
        assert!(!SocketStack::output("t-out", sockets.clone()).is_visible());
        assert_eq!(
            socket_wire_anchor_by_key(obj, SocketDirectionUi::Input, &sockets, "a"),
            None
        );
        assert_eq!(
            socket_wire_anchor_by_key(obj, SocketDirectionUi::Output, &sockets, "b"),
            None
        );
    }

    #[test]
    fn input_and_output_stacks_align_to_bounding_box_center_left_and_center_right() {
        let obj = Bounds::new(point(px(100.0), px(40.0)), size(px(160.0), px(180.0)));
        let center_y = obj.top() + obj.size.height * 0.5; // 130.0

        let in_b = socket_stack_bounds(obj, SocketDirectionUi::Input, 3).unwrap();
        assert_eq!(in_b.size.width, px(11.0));
        assert_eq!(in_b.size.height, px(29.0));
        assert_eq!(in_b.left() + in_b.size.width * 0.5, obj.left());
        assert_eq!(in_b.top() + in_b.size.height * 0.5, center_y);

        let out_b = socket_stack_bounds(obj, SocketDirectionUi::Output, 1).unwrap();
        assert_eq!(out_b.size.width, px(11.0));
        assert_eq!(out_b.size.height, px(11.0));
        assert_eq!(out_b.left() + out_b.size.width * 0.5, obj.right());
        assert_eq!(out_b.top() + out_b.size.height * 0.5, center_y);
    }

    #[test]
    fn stack_height_scales_with_connected_count_and_ignores_unconnected() {
        assert_eq!(socket_stack_size(1).unwrap(), size(px(11.0), px(11.0)));
        assert_eq!(socket_stack_size(2).unwrap(), size(px(11.0), px(20.0)));
        assert_eq!(socket_stack_size(3).unwrap(), size(px(11.0), px(29.0)));

        let sockets = vec![
            SocketDefUi::input("in_off", "Off", SocketTypeUi::Bool),
            SocketDefUi::input("in_1", "Num", SocketTypeUi::Number).connected(true),
            SocketDefUi::output("out_1", "Color", SocketTypeUi::Color).connected(true),
            SocketDefUi::output("out_2", "Path", SocketTypeUi::Path).connected(true),
            SocketDefUi::output("out_off", "Off", SocketTypeUi::Text),
        ];

        let in_stack = SocketStack::input("s-in", sockets.clone());
        assert!(in_stack.is_visible());
        assert_eq!(in_stack.connected_sockets().len(), 1);

        let out_stack = SocketStack::output("s-out", sockets);
        assert!(out_stack.is_visible());
        assert_eq!(out_stack.connected_sockets().len(), 2);
    }

    #[test]
    fn wire_anchors_sit_on_outer_stack_edges_and_map_by_key() {
        let obj = Bounds::new(point(px(100.0), px(40.0)), size(px(160.0), px(180.0)));
        let sockets = vec![
            SocketDefUi::input("ignored", "Ignored", SocketTypeUi::Text),
            SocketDefUi::input("in_a", "Input A", SocketTypeUi::Number).connected(true),
            SocketDefUi::input("in_b", "Input B", SocketTypeUi::Color).connected(true),
            SocketDefUi::output("out_a", "Output A", SocketTypeUi::Number).connected(true),
            SocketDefUi::output("out_b", "Output B", SocketTypeUi::Color).connected(true),
            SocketDefUi::output("out_c", "Output C", SocketTypeUi::Path).connected(true),
        ];

        let in_bounds = socket_stack_bounds(obj, SocketDirectionUi::Input, 2).unwrap();
        let in_a =
            socket_wire_anchor_by_key(obj, SocketDirectionUi::Input, &sockets, "in_a").unwrap();
        let in_b =
            socket_wire_anchor_by_key(obj, SocketDirectionUi::Input, &sockets, "in_b").unwrap();
        assert_eq!(in_a.x, in_bounds.left());
        assert_eq!(in_b.x, in_bounds.left());
        assert_eq!(in_a.y, in_bounds.top() + px(1.0 + 0.5 * 9.0));
        assert_eq!(in_b.y, in_bounds.top() + px(1.0 + 1.5 * 9.0));
        assert_eq!(
            socket_wire_anchor_by_key(obj, SocketDirectionUi::Input, &sockets, "ignored"),
            None
        );

        let out_bounds = socket_stack_bounds(obj, SocketDirectionUi::Output, 3).unwrap();
        let out_c =
            socket_wire_anchor_by_key(obj, SocketDirectionUi::Output, &sockets, "out_c").unwrap();
        assert_eq!(out_c.x, out_bounds.right());
        assert_eq!(out_c.y, out_bounds.top() + px(1.0 + 2.5 * 9.0));
    }

    #[test]
    fn custom_stack_width_scales_bounds_and_wire_anchors() {
        let obj = Bounds::new(point(px(40.0), px(20.0)), size(px(200.0), px(100.0)));
        let custom_w = 13.0;
        let sockets = vec![
            SocketDefUi::output("a", "A", SocketTypeUi::Number).connected(true),
            SocketDefUi::output("b", "B", SocketTypeUi::Color).connected(true),
        ];

        let sb =
            socket_stack_bounds_with_width(obj, SocketDirectionUi::Output, 2, custom_w).unwrap();
        assert_eq!(sb.size.width, px(13.0));
        assert_eq!(sb.size.height, px(24.0));
        assert_eq!(sb.left() + sb.size.width * 0.5, obj.right());
        assert_eq!(
            sb.top() + sb.size.height * 0.5,
            obj.top() + obj.size.height * 0.5
        );

        let anchor = socket_wire_anchor_by_key_with_width(
            obj,
            SocketDirectionUi::Output,
            &sockets,
            "b",
            custom_w,
        )
        .unwrap();
        assert_eq!(anchor.x, sb.right());
        assert_eq!(anchor.y, sb.top() + px(1.0 + 1.5 * 11.0));
    }

    #[test]
    fn wire_bezier_evaluates_endpoints_and_horizontal_midpoint() {
        let from = point(px(10.0), px(50.0));
        let to = point(px(110.0), px(50.0));
        assert_eq!(wire_bezier_point(from, to, 0.0), from);
        assert_eq!(wire_bezier_point(from, to, 1.0), to);
        assert_eq!(wire_bezier_point(from, to, 0.5), point(px(60.0), px(50.0)));
        assert_eq!(wire_bezier_point(from, to, -1.0), from);
        assert_eq!(wire_bezier_point(from, to, 2.0), to);
    }

    #[test]
    fn wire_hit_test_detects_points_near_curve_and_rejects_far_points() {
        let from = point(px(0.0), px(100.0));
        let to = point(px(120.0), px(140.0));
        let mid = wire_bezier_point(from, to, 0.5);
        assert!(wire_hit_test(from, to, mid, px(6.0)));
        assert!(wire_hit_test(
            from,
            to,
            point(mid.x, mid.y + px(5.0)),
            px(6.0)
        ));
        assert!(!wire_hit_test(
            from,
            to,
            point(mid.x, mid.y + px(24.0)),
            px(6.0)
        ));
    }

    #[test]
    fn wire_intersects_segment_detects_crossings_and_ignores_misses_or_zero_length() {
        let from = point(px(0.0), px(100.0));
        let to = point(px(140.0), px(100.0));
        assert!(wire_intersects_segment(
            from,
            to,
            point(px(70.0), px(60.0)),
            point(px(70.0), px(140.0))
        ));
        assert!(!wire_intersects_segment(
            from,
            to,
            point(px(70.0), px(40.0)),
            point(px(70.0), px(90.0))
        ));
        assert!(!wire_intersects_segment(
            from,
            to,
            point(px(70.0), px(100.0)),
            point(px(70.0), px(100.0))
        ));
    }

    #[test]
    fn node_connect_flow_transitions_and_states() {
        let theme = Theme::duckx_light();
        let mut flow: NodeConnectFlow<u32> = NodeConnectFlow::Idle;
        assert!(flow.is_idle());
        assert_eq!(flow.node_flow_state(1, true, &theme), NodeFlowState::Idle);

        flow.toggle_output(1);
        assert_eq!(
            flow.node_flow_state(1, true, &theme),
            NodeFlowState::PickingOutput
        );
        flow.toggle_output(1);
        assert!(flow.is_idle());

        flow.start_carrying(
            1,
            "out",
            "Out",
            SocketTypeUi::Color,
            point(px(10.0), px(20.0)),
        );
        assert!(flow.is_carrying());
        assert!(flow.update_cursor(point(px(30.0), px(40.0))));
        assert!(!flow.update_cursor(point(px(30.0), px(40.0))));
        assert_eq!(
            flow.node_flow_state(1, true, &theme),
            NodeFlowState::WireSource(SocketTypeUi::Color.color(&theme))
        );
        assert_eq!(
            flow.node_flow_state(2, true, &theme),
            NodeFlowState::TargetCandidate
        );
        assert_eq!(flow.node_flow_state(3, false, &theme), NodeFlowState::Idle);

        assert_eq!(flow.click_target(3, false), NodeFlowTargetAction::NoInputs);
        assert!(flow.is_carrying());
        assert_eq!(
            flow.click_target(2, true),
            NodeFlowTargetAction::OpenedInputPicker
        );
        assert_eq!(
            flow.node_flow_state(2, true, &theme),
            NodeFlowState::PickingInput(SocketTypeUi::Color.color(&theme))
        );
        assert_eq!(
            flow.pending_source(),
            Some((1, &SharedString::from("out"), SocketTypeUi::Color))
        );

        assert!(flow.retain_valid(|id| id == 1));
        assert!(flow.is_idle());
    }

    #[test]
    fn wire_cut_threshold_and_intersection() {
        let mut cut = NodeWireCut::new(point(px(70.0), px(60.0)));
        assert!(!cut.is_slash());
        assert_eq!(cut.preview_segment(), None);

        assert!(cut.update(point(px(70.0), px(62.0))));
        assert!(!cut.is_slash());

        assert!(cut.update(point(px(70.0), px(140.0))));
        assert!(cut.is_slash());
        assert!(cut.hits_wire(point(px(0.0), px(100.0)), point(px(140.0), px(100.0))));
        assert!(!cut.hits_wire(point(px(0.0), px(200.0)), point(px(140.0), px(200.0))));
    }

    #[test]
    fn socket_picker_position_flips_left_when_overflowing_right() {
        let stage = size(px(400.0), px(300.0));
        let left_pos = socket_picker_position(
            Bounds::new(point(px(20.0), px(40.0)), size(px(120.0), px(80.0))),
            stage,
            px(220.0),
            px(180.0),
            px(48.0),
        );
        assert_eq!(left_pos, point(px(154.0), px(48.0)));

        let right_pos = socket_picker_position(
            Bounds::new(point(px(260.0), px(40.0)), size(px(120.0), px(80.0))),
            stage,
            px(220.0),
            px(180.0),
            px(48.0),
        );
        assert_eq!(right_pos, point(px(26.0), px(48.0)));
    }

    #[test]
    fn socket_picker_at_cursor_clamps_inside_safe_bounds() {
        let safe = Bounds::new(point(px(40.0), px(56.0)), size(px(400.0), px(300.0)));
        let menu = size(px(220.0), px(160.0));
        assert_eq!(
            socket_picker_at_cursor(point(px(80.0), px(90.0)), menu, safe),
            point(px(80.0), px(90.0))
        );
        assert_eq!(
            socket_picker_at_cursor(point(px(500.0), px(400.0)), menu, safe),
            point(px(220.0), px(196.0))
        );
        assert_eq!(
            socket_picker_at_cursor(point(px(0.0), px(0.0)), menu, safe),
            point(px(40.0), px(56.0))
        );
    }
}
