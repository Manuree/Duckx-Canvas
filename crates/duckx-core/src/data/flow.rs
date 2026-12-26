//! Flow connectors: smooth curves that link canvas objects.
//!
//! A [`Flow`] stores only topology and style. Its curve is resolved from the
//! live transforms of its targets by [`Document::resolve_flow`], so moving a
//! target moves the curve without editing the flow.

use std::sync::Arc;

use crate::ObjectId;
use crate::data::document::Document;
use crate::data::payload::{Payload, Rgba};
use crate::math::{Aabb, Transform2D, Vec2};

/// One of the four edge midpoints of a target box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Compass4 {
    N,
    E,
    S,
    W,
}

/// One of the four edge midpoints or four corners of a target box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Compass8 {
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
    NW,
}

impl Compass4 {
    pub const ALL: [Self; 4] = [Self::N, Self::E, Self::S, Self::W];

    pub fn as_str(self) -> &'static str {
        Compass8::from(self).as_str()
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match Compass8::parse(raw)? {
            Compass8::N => Some(Self::N),
            Compass8::E => Some(Self::E),
            Compass8::S => Some(Self::S),
            Compass8::W => Some(Self::W),
            _ => None,
        }
    }
}

impl From<Compass4> for Compass8 {
    fn from(side: Compass4) -> Self {
        match side {
            Compass4::N => Self::N,
            Compass4::E => Self::E,
            Compass4::S => Self::S,
            Compass4::W => Self::W,
        }
    }
}

impl Compass8 {
    pub const ALL: [Self; 8] = [
        Self::N,
        Self::NE,
        Self::E,
        Self::SE,
        Self::S,
        Self::SW,
        Self::W,
        Self::NW,
    ];

    /// Port position in normalized local box space (origin top-left).
    pub fn uv(self) -> Vec2 {
        match self {
            Self::N => Vec2::new(0.5, 0.0),
            Self::NE => Vec2::new(1.0, 0.0),
            Self::E => Vec2::new(1.0, 0.5),
            Self::SE => Vec2::new(1.0, 1.0),
            Self::S => Vec2::new(0.5, 1.0),
            Self::SW => Vec2::new(0.0, 1.0),
            Self::W => Vec2::new(0.0, 0.5),
            Self::NW => Vec2::new(0.0, 0.0),
        }
    }

    /// Outward direction in local box space (not normalized for corners).
    pub fn local_normal(self) -> Vec2 {
        match self {
            Self::N => Vec2::new(0.0, -1.0),
            Self::NE => Vec2::new(1.0, -1.0),
            Self::E => Vec2::new(1.0, 0.0),
            Self::SE => Vec2::new(1.0, 1.0),
            Self::S => Vec2::new(0.0, 1.0),
            Self::SW => Vec2::new(-1.0, 1.0),
            Self::W => Vec2::new(-1.0, 0.0),
            Self::NW => Vec2::new(-1.0, -1.0),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::N => "n",
            Self::NE => "ne",
            Self::E => "e",
            Self::SE => "se",
            Self::S => "s",
            Self::SW => "sw",
            Self::W => "w",
            Self::NW => "nw",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|side| side.as_str().eq_ignore_ascii_case(raw.trim()))
    }
}

/// Which family of attachment points an end may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FlowAnchorMode {
    Free,
    Four,
    Eight,
}

/// Where a flow end attaches on its target's frame.
///
/// `None` sides pick, on every resolve, the allowed side that faces the other end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlowAnchor {
    /// A point on the frame edge in normalized local space.
    Free {
        u: f32,
        v: f32,
    },
    Four(Option<Compass4>),
    Eight(Option<Compass8>),
}

impl Default for FlowAnchor {
    fn default() -> Self {
        Self::Four(None)
    }
}

impl FlowAnchor {
    pub fn mode(self) -> FlowAnchorMode {
        match self {
            Self::Free { .. } => FlowAnchorMode::Free,
            Self::Four(_) => FlowAnchorMode::Four,
            Self::Eight(_) => FlowAnchorMode::Eight,
        }
    }

    /// Builds a free anchor, clamping `(u, v)` into the unit box.
    pub fn free(u: f32, v: f32) -> Self {
        Self::Free {
            u: clamp_unit(u),
            v: clamp_unit(v),
        }
    }

    /// Compact spec string: `auto4`, `auto8`, a compass side (`ne`), or `free:u,v`.
    pub fn spec(self) -> String {
        match self {
            Self::Four(None) => "auto4".into(),
            Self::Eight(None) => "auto8".into(),
            Self::Four(Some(side)) => side.as_str().into(),
            Self::Eight(Some(side)) => side.as_str().into(),
            Self::Free { u, v } => format!("free:{u:.3},{v:.3}"),
        }
    }

    /// Parses [`Self::spec`] output. A bare edge side (`n`) is a 4-way anchor and a
    /// corner (`ne`) an 8-way anchor.
    pub fn parse_spec(raw: &str) -> Option<Self> {
        let raw = raw.trim().to_ascii_lowercase();
        match raw.as_str() {
            "auto" | "auto4" => return Some(Self::Four(None)),
            "auto8" => return Some(Self::Eight(None)),
            _ => {}
        }
        if let Some(rest) = raw.strip_prefix("free:") {
            let (u, v) = rest.split_once(',')?;
            return Some(Self::free(u.trim().parse().ok()?, v.trim().parse().ok()?));
        }
        if let Some(side) = Compass4::parse(&raw) {
            return Some(Self::Four(Some(side)));
        }
        Compass8::parse(&raw).map(|side| Self::Eight(Some(side)))
    }
}

/// A spot inside the target in normalized local space, with an optional description.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowPointer {
    pub u: f32,
    pub v: f32,
    /// What the spot shows, for readers that cannot see the pixels.
    pub note: Option<Arc<str>>,
}

impl FlowPointer {
    pub fn new(u: f32, v: f32) -> Self {
        Self {
            u: clamp_unit(u),
            v: clamp_unit(v),
            note: None,
        }
    }

    pub fn with_note(mut self, note: Option<Arc<str>>) -> Self {
        self.note = note.filter(|n| !n.trim().is_empty());
        self
    }
}

/// One end of a [`Flow`].
#[derive(Clone, Debug, PartialEq)]
pub enum FlowEnd {
    /// Unattached point, offset by the flow object's translation so moving the
    /// flow moves its loose ends.
    Canvas(Vec2),
    Object {
        target: ObjectId,
        anchor: FlowAnchor,
        pointer: Option<FlowPointer>,
    },
}

impl FlowEnd {
    pub fn attached(target: ObjectId, anchor: FlowAnchor) -> Self {
        Self::Object {
            target,
            anchor,
            pointer: None,
        }
    }

    pub fn target(&self) -> Option<ObjectId> {
        match self {
            Self::Object { target, .. } => Some(*target),
            Self::Canvas(_) => None,
        }
    }

    pub fn anchor(&self) -> Option<FlowAnchor> {
        match self {
            Self::Object { anchor, .. } => Some(*anchor),
            Self::Canvas(_) => None,
        }
    }

    pub fn pointer(&self) -> Option<&FlowPointer> {
        match self {
            Self::Object { pointer, .. } => pointer.as_ref(),
            Self::Canvas(_) => None,
        }
    }
}

/// Which end of a flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FlowSide {
    Start,
    End,
}

/// Direction of a [`Flow`], derived from its arrowheads.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum FlowDirection {
    #[default]
    Forward,
    Backward,
    Both,
    None,
}

impl FlowDirection {
    pub fn from_arrows(arrow_start: bool, arrow_end: bool) -> Self {
        match (arrow_start, arrow_end) {
            (false, true) => Self::Forward,
            (true, false) => Self::Backward,
            (true, true) => Self::Both,
            (false, false) => Self::None,
        }
    }

    pub fn to_arrows(self) -> (bool, bool) {
        match self {
            Self::Forward => (false, true),
            Self::Backward => (true, false),
            Self::Both => (true, true),
            Self::None => (false, false),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::Backward => "backward",
            Self::Both => "both",
            Self::None => "none",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "forward" => Some(Self::Forward),
            "backward" => Some(Self::Backward),
            "both" => Some(Self::Both),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

impl FlowSide {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "start" | "from" => Some(Self::Start),
            "end" | "to" => Some(Self::End),
            _ => None,
        }
    }
}

/// Smooth connector between two canvas objects or points.
#[derive(Clone, Debug, PartialEq)]
pub struct Flow {
    pub start: FlowEnd,
    pub end: FlowEnd,
    /// Relationship name, e.g. `"calls"`.
    pub label: Option<Arc<str>>,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub stroke_dashed: bool,
    pub stroke_dash_length: f32,
    pub stroke_dash_gap: f32,
    pub arrow_start: bool,
    pub arrow_end: bool,
    pub arrow_size_ratio: f32,
}

const MAX_FLOW_STROKE_WIDTH: f32 = 64.0;
/// Extra world units around the stroke that still count as a click on the curve.
pub const FLOW_HIT_TOLERANCE: f32 = 4.0;

impl Flow {
    pub const DEFAULT_STROKE: Rgba = Rgba::new(0.47, 0.5, 0.56, 1.0);
    pub const DEFAULT_STROKE_WIDTH: f32 = 2.0;
    pub const DEFAULT_ARROW_SIZE_RATIO: f32 = 5.0;

    pub fn new(start: FlowEnd, end: FlowEnd) -> Self {
        Self {
            start,
            end,
            label: None,
            stroke: Self::DEFAULT_STROKE,
            stroke_width: Self::DEFAULT_STROKE_WIDTH,
            stroke_dashed: false,
            stroke_dash_length: 6.0,
            stroke_dash_gap: 6.0,
            arrow_start: false,
            arrow_end: true,
            arrow_size_ratio: Self::DEFAULT_ARROW_SIZE_RATIO,
        }
    }

    pub fn end(&self, side: FlowSide) -> &FlowEnd {
        match side {
            FlowSide::Start => &self.start,
            FlowSide::End => &self.end,
        }
    }

    pub fn end_mut(&mut self, side: FlowSide) -> &mut FlowEnd {
        match side {
            FlowSide::Start => &mut self.start,
            FlowSide::End => &mut self.end,
        }
    }

    /// Whether an arrowhead paints at `side`. A pointer end shows a pin instead.
    pub fn arrow_visible(&self, side: FlowSide) -> bool {
        let wanted = match side {
            FlowSide::Start => self.arrow_start,
            FlowSide::End => self.arrow_end,
        };
        wanted && self.end(side).pointer().is_none()
    }

    pub fn direction(&self) -> FlowDirection {
        FlowDirection::from_arrows(self.arrow_start, self.arrow_end)
    }

    pub fn set_direction(&mut self, direction: FlowDirection) {
        let (start, end) = direction.to_arrows();
        self.arrow_start = start;
        self.arrow_end = end;
    }

    pub fn targets(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.start.target().into_iter().chain(self.end.target())
    }

    pub fn references(&self, id: ObjectId) -> bool {
        self.targets().any(|t| t == id)
    }

    pub fn set_label(&mut self, label: Option<&str>) {
        self.label = label
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(Arc::from);
    }

    pub fn set_arrow_size_ratio(&mut self, ratio: f32) {
        self.arrow_size_ratio = if ratio.is_finite() {
            ratio.clamp(0.1, 64.0)
        } else {
            Self::DEFAULT_ARROW_SIZE_RATIO
        };
    }

    pub fn set_stroke_width(&mut self, width: f32) {
        self.stroke_width = if width.is_finite() {
            width.clamp(0.0, MAX_FLOW_STROKE_WIDTH)
        } else {
            Self::DEFAULT_STROKE_WIDTH
        };
    }

    /// Changes the anchor family of every attached end, keeping its target and pointer.
    ///
    /// Switching to `Free` pins the anchor at the side the end currently resolves to.
    pub fn set_anchor_mode(&mut self, mode: FlowAnchorMode, resolved: Option<&FlowGeometry>) {
        for side in [FlowSide::Start, FlowSide::End] {
            let free_uv = resolved.map(|g| g.endpoint(side).port_uv);
            if let FlowEnd::Object { anchor, .. } = self.end_mut(side) {
                *anchor = match mode {
                    FlowAnchorMode::Four => FlowAnchor::Four(None),
                    FlowAnchorMode::Eight => FlowAnchor::Eight(None),
                    FlowAnchorMode::Free => match (*anchor, free_uv) {
                        (FlowAnchor::Free { u, v }, _) => FlowAnchor::Free { u, v },
                        (_, Some(uv)) => FlowAnchor::free(uv.x, uv.y),
                        (_, None) => FlowAnchor::free(0.5, 0.0),
                    },
                };
            }
        }
    }

    /// Rewrites targets through `map`. Ends whose target maps to `None` become
    /// canvas points at their resolved world position in `resolved`, stored
    /// relative to `origin` (the flow object's translation).
    pub fn remap_targets(
        &mut self,
        resolved: Option<&FlowGeometry>,
        origin: Vec2,
        mut map: impl FnMut(ObjectId) -> Option<ObjectId>,
    ) {
        for side in [FlowSide::Start, FlowSide::End] {
            let fallback = resolved.map(|g| sub(g.endpoint(side).point, origin));
            let end = self.end_mut(side);
            let FlowEnd::Object { target, .. } = end else {
                continue;
            };
            match map(*target) {
                Some(next) => *target = next,
                None => *end = FlowEnd::Canvas(fallback.unwrap_or(Vec2::ZERO)),
            }
        }
    }

    pub(crate) fn scale_parameters(&mut self, factor: f32) {
        self.set_stroke_width(self.stroke_width * factor);
        if self.stroke_dashed {
            self.stroke_dash_length = (self.stroke_dash_length * factor).clamp(1.0, 256.0);
            self.stroke_dash_gap = (self.stroke_dash_gap * factor).clamp(1.0, 256.0);
        }
        let ratio = self.arrow_size_ratio * factor;
        self.arrow_size_ratio = if ratio.is_finite() {
            ratio.clamp(0.1, 64.0)
        } else {
            Self::DEFAULT_ARROW_SIZE_RATIO
        };
    }
}

/// One resolved end of a flow curve in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowEndpoint {
    /// Where the curve starts or stops (the pointer spot for a pointer end).
    pub point: Vec2,
    /// Unit outward direction the curve leaves along.
    pub dir: Vec2,
    /// Attachment on the frame edge in world space (equals `point` without a pointer).
    pub port: Vec2,
    /// Attachment on the frame edge in normalized local space, `(0.5, 0.5)` for canvas ends.
    pub port_uv: Vec2,
    /// Whether this end shows a pointer pin.
    pub pinned: bool,
}

/// World-space curve of one flow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowGeometry {
    pub start: FlowEndpoint,
    pub end: FlowEndpoint,
    pub cubic: duckx_geom::CubicBez,
}

impl FlowGeometry {
    pub fn endpoint(&self, side: FlowSide) -> &FlowEndpoint {
        match side {
            FlowSide::Start => &self.start,
            FlowSide::End => &self.end,
        }
    }

    /// Curve control points `[p0, p1, p2, p3]` in world space.
    pub fn control_points(&self) -> [Vec2; 4] {
        let c = self.cubic;
        [c.p0, c.p1, c.p2, c.p3].map(|p| Vec2::new(p.x as f32, p.y as f32))
    }

    pub fn point_at(&self, t: f32) -> Vec2 {
        use duckx_geom::ParamCurve as _;
        let p = self.cubic.eval(f64::from(t.clamp(0.0, 1.0)));
        Vec2::new(p.x as f32, p.y as f32)
    }

    pub fn midpoint(&self) -> Vec2 {
        self.point_at(0.5)
    }

    /// Pointer pin positions (at most two).
    pub fn pins(&self) -> impl Iterator<Item = Vec2> + '_ {
        [&self.start, &self.end]
            .into_iter()
            .filter(|e| e.pinned)
            .map(|e| e.point)
    }

    /// Tight curve bounds, without stroke padding.
    pub fn aabb(&self) -> Aabb {
        use duckx_geom::ParamCurveExtrema as _;
        let r = self.cubic.bounding_box();
        Aabb {
            min: Vec2::new(r.x0 as f32, r.y0 as f32),
            max: Vec2::new(r.x1 as f32, r.y1 as f32),
        }
    }

    /// Distance from `point` to the curve in world units.
    pub fn distance_to(&self, point: Vec2) -> f32 {
        use duckx_geom::ParamCurveNearest as _;
        let p = duckx_geom::Point::new(f64::from(point.x), f64::from(point.y));
        self.cubic.nearest(p, 1e-3).distance_sq.sqrt() as f32
    }
}

fn clamp_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

fn unit(v: Vec2) -> Option<Vec2> {
    let len = v.x.hypot(v.y);
    (len.is_finite() && len > 1e-6).then(|| Vec2::new(v.x / len, v.y / len))
}

fn dot(a: Vec2, b: Vec2) -> f32 {
    a.x * b.x + a.y * b.y
}

fn sub(a: Vec2, b: Vec2) -> Vec2 {
    Vec2::new(a.x - b.x, a.y - b.y)
}

/// Target frame used to resolve one attached end.
#[derive(Clone, Copy)]
struct TargetBox {
    transform: Transform2D,
    size: Vec2,
}

impl TargetBox {
    fn world(self, uv: Vec2) -> Vec2 {
        self.transform
            .map_point(Vec2::new(uv.x * self.size.x, uv.y * self.size.y), self.size)
    }

    fn center(self) -> Vec2 {
        self.world(Vec2::new(0.5, 0.5))
    }

    fn world_dir(self, local: Vec2) -> Vec2 {
        unit(self.transform.map_vector(local)).unwrap_or(Vec2::new(1.0, 0.0))
    }

    /// Picks the side from `sides` whose port points most toward `toward`.
    fn best_side(self, sides: impl IntoIterator<Item = Compass8>, toward: Vec2) -> Compass8 {
        let center = self.center();
        let want = unit(sub(toward, center)).unwrap_or(Vec2::new(1.0, 0.0));
        let mut best = (Compass8::E, f32::NEG_INFINITY);
        for side in sides {
            let port_dir = unit(sub(self.world(side.uv()), center))
                .unwrap_or_else(|| self.world_dir(side.local_normal()));
            let score = dot(port_dir, want);
            if score > best.1 + 1e-4 {
                best = (side, score);
            }
        }
        best.0
    }

    /// Port uv and local outward normal for `anchor`, auto sides facing `toward`.
    fn port(self, anchor: FlowAnchor, toward: Vec2) -> (Vec2, Vec2) {
        let side = match anchor {
            FlowAnchor::Free { u, v } => return free_port(u, v, self.size),
            FlowAnchor::Four(Some(side)) => side.into(),
            FlowAnchor::Eight(Some(side)) => side,
            FlowAnchor::Four(None) => self.best_side(Compass4::ALL.map(Compass8::from), toward),
            FlowAnchor::Eight(None) => self.best_side(Compass8::ALL, toward),
        };
        (side.uv(), side.local_normal())
    }
}

/// Projects `(u, v)` onto the nearest frame edge and returns `(uv, local_normal)`.
fn free_port(u: f32, v: f32, size: Vec2) -> (Vec2, Vec2) {
    let (u, v) = (clamp_unit(u), clamp_unit(v));
    let w = size.x.abs().max(1e-3);
    let h = size.y.abs().max(1e-3);
    let candidates = [
        (v * h, Vec2::new(u, 0.0), Vec2::new(0.0, -1.0)),
        ((1.0 - u) * w, Vec2::new(1.0, v), Vec2::new(1.0, 0.0)),
        ((1.0 - v) * h, Vec2::new(u, 1.0), Vec2::new(0.0, 1.0)),
        (u * w, Vec2::new(0.0, v), Vec2::new(-1.0, 0.0)),
    ];
    let (_, uv, normal) = candidates
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("four candidates");
    (uv, normal)
}

/// Normalized `(u, v)` of `world` inside `target`'s frame, unclamped.
pub fn flow_target_uv(document: &Document, target: ObjectId, world: Vec2) -> Option<Vec2> {
    let target = document.flow_target_box(target)?;
    let local = target.transform.unmap_point(world, target.size);
    Some(Vec2::new(
        local.x / target.size.x.abs().max(1e-3),
        local.y / target.size.y.abs().max(1e-3),
    ))
}

/// World port positions for `mode` on `target`, with their anchors (for port dots and snapping).
pub fn flow_target_ports(
    document: &Document,
    target: ObjectId,
    mode: FlowAnchorMode,
) -> Vec<(FlowAnchor, Vec2)> {
    let Some(target) = document.flow_target_box(target) else {
        return Vec::new();
    };
    match mode {
        FlowAnchorMode::Free => Vec::new(),
        FlowAnchorMode::Four => Compass4::ALL
            .into_iter()
            .map(|s| {
                (
                    FlowAnchor::Four(Some(s)),
                    target.world(Compass8::from(s).uv()),
                )
            })
            .collect(),
        FlowAnchorMode::Eight => Compass8::ALL
            .into_iter()
            .map(|s| (FlowAnchor::Eight(Some(s)), target.world(s.uv())))
            .collect(),
    }
}

/// World point on the frame edge of `target` closest to `world`, with its free anchor.
pub fn flow_target_edge_point(
    document: &Document,
    target: ObjectId,
    world: Vec2,
) -> Option<(FlowAnchor, Vec2)> {
    let uv = flow_target_uv(document, target, world)?;
    let tb = document.flow_target_box(target)?;
    let (edge_uv, _) = free_port(uv.x, uv.y, tb.size);
    Some((FlowAnchor::free(edge_uv.x, edge_uv.y), tb.world(edge_uv)))
}

/// World-space corners of `target`'s frame (for hover outlines).
pub fn flow_target_corners(document: &Document, target: ObjectId) -> Option<[Vec2; 4]> {
    let tb = document.flow_target_box(target)?;
    Some(
        [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.0, 1.0),
        ]
        .map(|uv| tb.world(uv)),
    )
}

impl Document {
    /// Whether `id` can host a flow end. Flows cannot attach to other flows.
    pub fn is_flow_target(&self, id: ObjectId) -> bool {
        self.flow_target_box(id).is_some()
    }

    fn flow_target_box(&self, id: ObjectId) -> Option<TargetBox> {
        let object = self.objects.get(id)?;
        let payload = self.payloads.get(object.payload())?;
        if matches!(payload, Payload::Flow(_)) {
            return None;
        }
        Some(TargetBox {
            transform: object.transform(),
            size: payload.size(),
        })
    }

    /// Ids of every live flow object, back to front.
    pub fn flow_ids(&self) -> Vec<ObjectId> {
        let mut ids: Vec<(i32, ObjectId)> = self
            .objects
            .iter()
            .filter(|(_, object)| {
                matches!(self.payloads.get(object.payload()), Some(Payload::Flow(_)))
            })
            .map(|(id, object)| (object.z_index(), id))
            .collect();
        ids.sort_by_key(|(z, id)| (*z, id.index(), id.generation()));
        ids.into_iter().map(|(_, id)| id).collect()
    }

    /// Flows with an end attached to `target`.
    pub fn flows_referencing(&self, target: ObjectId) -> Vec<ObjectId> {
        self.flow_ids()
            .into_iter()
            .filter(|&id| {
                matches!(self.object_payload_ref(id), Some(Payload::Flow(f)) if f.references(target))
            })
            .collect()
    }

    /// Flows outside `ids` whose attached ends all target objects in `ids`.
    /// Copy and duplicate bring these along with their targets.
    pub fn flows_between(&self, ids: &std::collections::HashSet<ObjectId>) -> Vec<ObjectId> {
        self.flow_ids()
            .into_iter()
            .filter(|id| !ids.contains(id))
            .filter(|&id| {
                let Some(Payload::Flow(flow)) = self.object_payload_ref(id) else {
                    return false;
                };
                let mut targets = flow.targets().peekable();
                targets.peek().is_some() && targets.all(|target| ids.contains(&target))
            })
            .collect()
    }

    /// Curve bounds padded for stroke and arrowheads.
    pub(crate) fn flow_world_aabb(&self, flow: &Flow, origin: Vec2) -> Option<Aabb> {
        let aabb = self.resolve_flow_at(flow, origin)?.aabb();
        let pad = flow.stroke_width * 0.5
            + if flow.arrow_start || flow.arrow_end {
                flow.stroke_width * flow.arrow_size_ratio * 0.5
            } else {
                0.0
            }
            + 1.0;
        Some(Aabb {
            min: Vec2::new(aabb.min.x - pad, aabb.min.y - pad),
            max: Vec2::new(aabb.max.x + pad, aabb.max.y + pad),
        })
    }

    pub(crate) fn flow_hits_point(&self, id: ObjectId, point: Vec2) -> bool {
        let Some(Payload::Flow(flow)) = self.object_payload_ref(id) else {
            return false;
        };
        let Some(geometry) = self.resolve_flow(id) else {
            return false;
        };
        geometry.distance_to(point) <= flow.stroke_width * 0.5 + FLOW_HIT_TOLERANCE
    }

    /// Turns every flow end attached to `target` into a canvas point at its current spot.
    ///
    /// Returns the `(flow, before, after)` payloads that changed, for undo records.
    pub(crate) fn detach_flows_from(
        &mut self,
        target: ObjectId,
    ) -> Vec<(ObjectId, Payload, Payload)> {
        let mut changed = Vec::new();
        for id in self.flows_referencing(target) {
            let Some(Payload::Flow(before)) = self.object_payload(id) else {
                continue;
            };
            let resolved = self.resolve_flow(id);
            let origin = self.flow_origin(id);
            let mut after = before.clone();
            after.remap_targets(resolved.as_ref(), origin, |t| (t != target).then_some(t));
            let (before, after) = (Payload::Flow(before), Payload::Flow(after));
            if self.replace_payload(id, after.clone()) {
                changed.push((id, before, after));
            }
        }
        changed
    }

    /// Resolves the world curve of flow object `id`.
    pub fn resolve_flow(&self, id: ObjectId) -> Option<FlowGeometry> {
        let Payload::Flow(flow) = self.object_payload_ref(id)? else {
            return None;
        };
        self.resolve_flow_at(flow, self.flow_origin(id))
    }

    /// Translation of flow object `id`, which offsets its canvas ends.
    pub fn flow_origin(&self, id: ObjectId) -> Vec2 {
        self.objects
            .get(id)
            .map_or(Vec2::ZERO, |object| object.transform().translation)
    }

    /// Resolves `flow` as if it were an object at the identity transform.
    pub fn resolve_flow_payload(&self, flow: &Flow) -> Option<FlowGeometry> {
        self.resolve_flow_at(flow, Vec2::ZERO)
    }

    /// Resolves the world curve of `flow` with its canvas ends offset by `origin`.
    pub fn resolve_flow_at(&self, flow: &Flow, origin: Vec2) -> Option<FlowGeometry> {
        let canvas_point = |p: Vec2| Vec2::new(p.x + origin.x, p.y + origin.y);
        let reference = |end: &FlowEnd| -> Option<Vec2> {
            match end {
                FlowEnd::Canvas(p) => Some(canvas_point(*p)),
                FlowEnd::Object {
                    target, pointer, ..
                } => {
                    let tb = self.flow_target_box(*target)?;
                    Some(match pointer {
                        Some(p) => tb.world(Vec2::new(p.u, p.v)),
                        None => tb.center(),
                    })
                }
            }
        };
        let start_ref = reference(&flow.start)?;
        let end_ref = reference(&flow.end)?;
        let start = self.resolve_attached(&flow.start, end_ref);
        let end = self.resolve_attached(&flow.end, start_ref);
        let canvas = |p: Vec2, other: Vec2| FlowEndpoint {
            point: p,
            dir: unit(sub(other, p)).unwrap_or(Vec2::new(1.0, 0.0)),
            port: p,
            port_uv: Vec2::new(0.5, 0.5),
            pinned: false,
        };
        let (start, end) = match (start, end) {
            (Some(s), Some(e)) => (s, e),
            (Some(s), None) => (s, canvas(end_ref, s.port)),
            (None, Some(e)) => (canvas(start_ref, e.port), e),
            (None, None) => (canvas(start_ref, end_ref), canvas(end_ref, start_ref)),
        };
        let pt = |v: Vec2| duckx_geom::Point::new(f64::from(v.x), f64::from(v.y));
        let dv = |v: Vec2| duckx_geom::Vec2::new(f64::from(v.x), f64::from(v.y));
        let cubic =
            duckx_geom::flow_cubic(pt(start.point), dv(start.dir), pt(end.point), dv(end.dir));
        Some(FlowGeometry { start, end, cubic })
    }

    fn resolve_attached(&self, end: &FlowEnd, toward: Vec2) -> Option<FlowEndpoint> {
        let FlowEnd::Object {
            target,
            anchor,
            pointer,
        } = end
        else {
            return None;
        };
        let tb = self.flow_target_box(*target)?;
        let (uv, normal) = tb.port(*anchor, toward);
        let port = tb.world(uv);
        let point = pointer
            .as_ref()
            .map_or(port, |p| tb.world(Vec2::new(p.u, p.v)));
        Some(FlowEndpoint {
            point,
            dir: tb.world_dir(normal),
            port,
            port_uv: uv,
            pinned: pointer.is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(doc: &mut Document, x: f32, y: f32, w: f32, h: f32, rotation: f32) -> ObjectId {
        doc.add_group(
            "box",
            crate::data::Group::new(w, h),
            Transform2D {
                translation: Vec2::new(x, y),
                rotation,
                scale: Vec2::new(1.0, 1.0),
            },
            None,
        )
        .unwrap()
    }

    fn near(a: Vec2, b: Vec2) {
        assert!(
            (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3,
            "{a} != {b}"
        );
    }

    #[test]
    fn auto_four_picks_the_facing_sides() {
        let mut doc = Document::new();
        let a = rect(&mut doc, 0.0, 0.0, 100.0, 50.0, 0.0);
        let b = rect(&mut doc, 300.0, 0.0, 100.0, 50.0, 0.0);
        let flow = Flow::new(
            FlowEnd::attached(a, FlowAnchor::Four(None)),
            FlowEnd::attached(b, FlowAnchor::Four(None)),
        );
        let g = doc.resolve_flow_payload(&flow).unwrap();
        near(g.start.point, Vec2::new(100.0, 25.0));
        near(g.end.point, Vec2::new(300.0, 25.0));
        near(g.start.dir, Vec2::new(1.0, 0.0));
        near(g.end.dir, Vec2::new(-1.0, 0.0));
    }

    #[test]
    fn auto_eight_uses_corners_for_diagonal_neighbors() {
        let mut doc = Document::new();
        let a = rect(&mut doc, 0.0, 0.0, 100.0, 100.0, 0.0);
        let b = rect(&mut doc, 300.0, 300.0, 100.0, 100.0, 0.0);
        let flow = Flow::new(
            FlowEnd::attached(a, FlowAnchor::Eight(None)),
            FlowEnd::attached(b, FlowAnchor::Eight(None)),
        );
        let g = doc.resolve_flow_payload(&flow).unwrap();
        near(g.start.point, Vec2::new(100.0, 100.0));
        near(g.end.point, Vec2::new(300.0, 300.0));
    }

    #[test]
    fn fixed_sides_follow_a_rotated_target() {
        let mut doc = Document::new();
        let a = rect(
            &mut doc,
            0.0,
            0.0,
            100.0,
            100.0,
            std::f32::consts::FRAC_PI_2,
        );
        let flow = Flow::new(
            FlowEnd::attached(a, FlowAnchor::Four(Some(Compass4::E))),
            FlowEnd::Canvas(Vec2::new(500.0, 500.0)),
        );
        let g = doc.resolve_flow_payload(&flow).unwrap();
        // East edge rotates a quarter turn clockwise (y down) onto the bottom edge.
        near(g.start.point, Vec2::new(50.0, 100.0));
        near(g.start.dir, Vec2::new(0.0, 1.0));
    }

    #[test]
    fn pointer_ends_inside_the_target_and_enters_from_the_anchor_side() {
        let mut doc = Document::new();
        let img = rect(&mut doc, 200.0, 0.0, 200.0, 100.0, 0.0);
        let mut flow = Flow::new(
            FlowEnd::Canvas(Vec2::new(0.0, 50.0)),
            FlowEnd::Object {
                target: img,
                anchor: FlowAnchor::Four(None),
                pointer: Some(FlowPointer::new(0.25, 0.5)),
            },
        );
        let g = doc.resolve_flow_payload(&flow).unwrap();
        near(g.end.point, Vec2::new(250.0, 50.0));
        near(g.end.port, Vec2::new(200.0, 50.0));
        near(g.end.dir, Vec2::new(-1.0, 0.0));
        assert!(g.end.pinned);
        assert!(!flow.arrow_visible(FlowSide::End));
        flow.end = FlowEnd::attached(img, FlowAnchor::Four(None));
        assert!(flow.arrow_visible(FlowSide::End));
    }

    #[test]
    fn free_anchor_projects_onto_the_nearest_edge() {
        let mut doc = Document::new();
        let a = rect(&mut doc, 0.0, 0.0, 100.0, 100.0, 0.0);
        let flow = Flow::new(
            FlowEnd::attached(a, FlowAnchor::free(0.3, 0.9)),
            FlowEnd::Canvas(Vec2::new(0.0, 500.0)),
        );
        let g = doc.resolve_flow_payload(&flow).unwrap();
        near(g.start.point, Vec2::new(30.0, 100.0));
        near(g.start.dir, Vec2::new(0.0, 1.0));
    }

    #[test]
    fn anchor_specs_round_trip() {
        for anchor in [
            FlowAnchor::Four(None),
            FlowAnchor::Eight(None),
            FlowAnchor::Four(Some(Compass4::W)),
            FlowAnchor::Eight(Some(Compass8::NE)),
            FlowAnchor::free(0.25, 1.0),
        ] {
            assert_eq!(FlowAnchor::parse_spec(&anchor.spec()), Some(anchor));
        }
        assert_eq!(FlowAnchor::parse_spec("bogus"), None);
    }

    #[test]
    fn flows_cannot_target_flows() {
        let mut doc = Document::new();
        let a = rect(&mut doc, 0.0, 0.0, 10.0, 10.0, 0.0);
        let f = doc
            .add_flow(
                "f",
                Flow::new(
                    FlowEnd::attached(a, FlowAnchor::default()),
                    FlowEnd::Canvas(Vec2::new(100.0, 0.0)),
                ),
            )
            .unwrap();
        assert!(doc.is_flow_target(a));
        assert!(!doc.is_flow_target(f));
    }

    #[test]
    fn flow_hit_tests_above_objects_while_target_hit_test_ignores_flows() {
        let mut doc = Document::new();
        let bg = doc
            .add_text(
                "bg",
                crate::data::Text::new("background"),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let bg_box = doc.world_aabb(bg).unwrap();
        let y = (bg_box.min.y + bg_box.max.y) * 0.5;
        let f = doc
            .add_flow(
                "f",
                Flow::new(
                    FlowEnd::Canvas(Vec2::new(bg_box.min.x - 40.0, y)),
                    FlowEnd::Canvas(Vec2::new(bg_box.max.x + 40.0, y)),
                ),
            )
            .unwrap();
        let mid = doc.resolve_flow(f).unwrap().midpoint();
        assert_eq!(doc.hit_test(mid), Some(f));
        assert_eq!(doc.hit_test_flow_target_in_scope(mid, None), Some(bg));
    }

    #[test]
    fn flow_between_group_members_is_in_edit_scope_and_selectable_inside_group() {
        let mut doc = Document::new();
        let group = doc
            .add_group(
                "Group 1",
                crate::data::Group::new(320.0, 140.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let bg = doc
            .add_text("bg", crate::data::Text::new("background"), Transform2D::IDENTITY, Some(group))
            .unwrap();
        let bg_box = doc.world_aabb(bg).unwrap();
        let y = (bg_box.min.y + bg_box.max.y) * 0.5;
        let a = doc
            .add_text(
                "a",
                crate::data::Text::new("A"),
                Transform2D {
                    translation: Vec2::new(bg_box.min.x - 40.0, y),
                    ..Transform2D::IDENTITY
                },
                Some(group),
            )
            .unwrap();
        let b = doc
            .add_text(
                "b",
                crate::data::Text::new("B"),
                Transform2D {
                    translation: Vec2::new(bg_box.max.x + 40.0, y),
                    ..Transform2D::IDENTITY
                },
                Some(group),
            )
            .unwrap();
        let outside = doc
            .add_text(
                "outside",
                crate::data::Text::new("Out"),
                Transform2D {
                    translation: Vec2::new(-500.0, 300.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();

        let internal_flow = doc
            .add_flow(
                "internal",
                Flow::new(
                    FlowEnd::attached(a, FlowAnchor::Four(Some(Compass4::E))),
                    FlowEnd::attached(b, FlowAnchor::Four(Some(Compass4::W))),
                ),
            )
            .unwrap();
        let cross_flow = doc
            .add_flow(
                "cross",
                Flow::new(
                    FlowEnd::attached(a, FlowAnchor::default()),
                    FlowEnd::attached(outside, FlowAnchor::default()),
                ),
            )
            .unwrap();
        let group_outer_flow = doc
            .add_flow(
                "outer",
                Flow::new(
                    FlowEnd::attached(group, FlowAnchor::default()),
                    FlowEnd::attached(outside, FlowAnchor::default()),
                ),
            )
            .unwrap();

        let internal_mid = doc.resolve_flow(internal_flow).unwrap().midpoint();
        assert!(crate::data::in_edit_scope(&doc, internal_flow, group));
        assert_eq!(
            crate::data::resolve_in_scope(&doc, internal_flow, Some(group)),
            Some(internal_flow)
        );
        assert_eq!(
            doc.hit_test_in_scope(internal_mid, Some(group)),
            Some(internal_flow)
        );
        // Outside the group, clicking the internal flow selects the group instead.
        assert_eq!(
            crate::data::resolve_in_scope(&doc, internal_flow, None),
            Some(group)
        );
        assert_eq!(doc.hit_test(internal_mid), Some(group));
        assert_eq!(
            crate::data::resolve_in_scope(&doc, cross_flow, None),
            Some(cross_flow)
        );
        assert_eq!(
            crate::data::resolve_in_scope(&doc, group_outer_flow, None),
            Some(group_outer_flow)
        );
        assert!(!crate::data::in_edit_scope(&doc, cross_flow, group));
        assert_eq!(
            crate::data::resolve_in_scope(&doc, cross_flow, Some(group)),
            None
        );
        assert!(!crate::data::in_edit_scope(&doc, group_outer_flow, group));
        assert_eq!(
            crate::data::resolve_in_scope(&doc, group_outer_flow, Some(group)),
            None
        );

        // Nested group promotion: outer -> inner -> flow.
        let inner = doc
            .add_group("Inner", crate::data::Group::new(160.0, 80.0), Transform2D::IDENTITY, Some(group))
            .unwrap();
        let ia = doc
            .add_text("ia", crate::data::Text::new("IA"), Transform2D::IDENTITY, Some(inner))
            .unwrap();
        let ib = doc
            .add_text("ib", crate::data::Text::new("IB"), Transform2D::IDENTITY, Some(inner))
            .unwrap();
        let nested_flow = doc
            .add_flow(
                "nested",
                Flow::new(
                    FlowEnd::attached(ia, FlowAnchor::default()),
                    FlowEnd::attached(ib, FlowAnchor::default()),
                ),
            )
            .unwrap();
        assert_eq!(
            crate::data::resolve_in_scope(&doc, nested_flow, None),
            Some(group)
        );
        assert_eq!(
            crate::data::resolve_in_scope(&doc, nested_flow, Some(group)),
            Some(inner)
        );
        assert_eq!(
            crate::data::resolve_in_scope(&doc, nested_flow, Some(inner)),
            Some(nested_flow)
        );
    }
}
