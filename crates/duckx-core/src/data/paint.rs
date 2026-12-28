//! SVG-capable vector paint model (`Solid`, `LinearGradient`, `RadialGradient`).
//!
//! Coordinates live in normalized `[0..1] × [0..1]` local bounding-box space
//! (`objectBoundingBox` convention) so gradients naturally scale with the path
//! frame. An optional 2D affine `transform` (`[sx, ky, kx, sy, tx, ty]`) stores
//! shear or non-uniform scaling imported from SVG `gradientTransform`.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::data::Rgba;
use crate::math::Vec2;

/// How a gradient behaves outside its `[0..1]` stop range (`spreadMethod` in SVG).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientSpread {
    #[default]
    Pad,
    Reflect,
    Repeat,
}

impl GradientSpread {
    pub fn is_default(&self) -> bool {
        *self == Self::Pad
    }
}

/// One color stop along a [`LinearGradient`] or [`RadialGradient`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub offset: f32,
    pub color: Rgba,
}

impl GradientStop {
    pub fn new(offset: f32, color: Rgba) -> Self {
        Self {
            offset: clamp_unit(offset),
            color,
        }
    }

    /// Clamps `offset` and all RGBA channels to finite `0.0..=1.0`.
    pub fn sanitized(self) -> Self {
        Self {
            offset: clamp_unit(self.offset),
            color: clamp_rgba(self.color),
        }
    }
}

fn clamp_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn clamp_rgba(c: Rgba) -> Rgba {
    Rgba {
        r: clamp_unit(c.r),
        g: clamp_unit(c.g),
        b: clamp_unit(c.b),
        a: clamp_unit(c.a),
    }
}

fn mix_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = clamp_unit(t);
    let inv = 1.0 - t;
    Rgba {
        r: a.r * inv + b.r * t,
        g: a.g * inv + b.g * t,
        b: a.b * inv + b.b * t,
        a: a.a * inv + b.a * t,
    }
}

fn sanitize_stops(stops: &[GradientStop]) -> Vec<GradientStop> {
    let mut out: Vec<GradientStop> = stops.iter().copied().map(GradientStop::sanitized).collect();
    out.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    match out.len() {
        0 => {
            out.push(GradientStop::new(0.0, Rgba::TRANSPARENT));
            out.push(GradientStop::new(1.0, Rgba::TRANSPARENT));
        }
        1 => {
            let c = out[0].color;
            out = vec![GradientStop::new(0.0, c), GradientStop::new(1.0, c)];
        }
        _ => {}
    }
    out
}

fn sample_stops(stops: &[GradientStop], t: f32) -> Rgba {
    if stops.is_empty() {
        return Rgba::TRANSPARENT;
    }
    let t = clamp_unit(t);
    if stops.len() == 1 || t <= stops[0].offset {
        return stops[0].color;
    }
    let last = stops.len() - 1;
    if t >= stops[last].offset {
        return stops[last].color;
    }
    for pair in stops.windows(2) {
        let (s0, s1) = (pair[0], pair[1]);
        if t <= s1.offset {
            let span = s1.offset - s0.offset;
            if span < 1e-6 {
                return s1.color;
            }
            return mix_rgba(s0.color, s1.color, (t - s0.offset) / span);
        }
    }
    stops[last].color
}

fn reverse_stops(stops: &[GradientStop]) -> Vec<GradientStop> {
    let mut out: Vec<GradientStop> = stops
        .iter()
        .map(|s| GradientStop::new((1.0 - s.offset).clamp(0.0, 1.0), s.color))
        .collect();
    out.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    out
}

fn sanitize_transform(transform: Option<[f32; 6]>) -> Option<[f32; 6]> {
    let t = transform?;
    if !t.iter().all(|v| v.is_finite()) {
        return None;
    }
    const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let is_identity = t
        .iter()
        .zip(IDENTITY.iter())
        .all(|(a, b)| (a - b).abs() <= 1e-5);
    if is_identity { None } else { Some(t) }
}

fn finite_vec2(v: Vec2, fallback: Vec2) -> Vec2 {
    if v.x.is_finite() && v.y.is_finite() {
        v
    } else {
        fallback
    }
}

/// Multi-stop linear gradient in normalized `[0..1] × [0..1]` local path space.
#[derive(Clone, Debug, PartialEq)]
pub struct LinearGradient {
    pub start: Vec2,
    pub end: Vec2,
    pub stops: Vec<GradientStop>,
    pub spread: GradientSpread,
    /// Optional 2D affine `[sx, ky, kx, sy, tx, ty]` in normalized space.
    pub transform: Option<[f32; 6]>,
}

#[derive(Serialize, Deserialize)]
struct LinearGradientWire {
    start: [f32; 2],
    end: [f32; 2],
    stops: Vec<GradientStop>,
    #[serde(default, skip_serializing_if = "GradientSpread::is_default")]
    spread: GradientSpread,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transform: Option<[f32; 6]>,
}

impl Serialize for LinearGradient {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        LinearGradientWire {
            start: [self.start.x, self.start.y],
            end: [self.end.x, self.end.y],
            stops: self.stops.clone(),
            spread: self.spread,
            transform: sanitize_transform(self.transform),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for LinearGradient {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let w = LinearGradientWire::deserialize(deserializer)?;
        Ok(Self {
            start: Vec2::new(w.start[0], w.start[1]),
            end: Vec2::new(w.end[0], w.end[1]),
            stops: w.stops,
            spread: w.spread,
            transform: w.transform,
        }
        .sanitized())
    }
}

impl LinearGradient {
    pub const MIN_STOPS: usize = 2;

    pub fn new(start: Vec2, end: Vec2, stops: Vec<GradientStop>) -> Self {
        Self {
            start,
            end,
            stops,
            spread: GradientSpread::Pad,
            transform: None,
        }
        .sanitized()
    }

    /// Builds a linear gradient from a CSS angle in degrees (`0°` bottom→top, `90°` left→right).
    pub fn from_angle(angle_deg: f32, stops: Vec<GradientStop>) -> Self {
        let angle = if angle_deg.is_finite() {
            angle_deg.rem_euclid(360.0)
        } else {
            0.0
        };
        let rad = angle.to_radians();
        let dx = rad.sin();
        let dy = -rad.cos();
        let half = 0.5 * (dx.abs() + dy.abs());
        let start = Vec2::new(0.5 - dx * half, 0.5 - dy * half);
        let end = Vec2::new(0.5 + dx * half, 0.5 + dy * half);
        Self::new(start, end, stops)
    }

    /// Returns the direction angle in CSS degrees `[0, 360)`.
    pub fn angle_degrees(&self) -> f32 {
        let dx = self.end.x - self.start.x;
        let dy = self.end.y - self.start.y;
        if !dx.is_finite() || !dy.is_finite() || (dx.abs() < 1e-6 && dy.abs() < 1e-6) {
            return 90.0;
        }
        let angle = dx.atan2(-dy).to_degrees().rem_euclid(360.0);
        if angle >= 360.0 || angle.abs() < 1e-5 {
            0.0
        } else {
            angle
        }
    }

    pub fn sanitized(&self) -> Self {
        Self {
            start: finite_vec2(self.start, Vec2::new(0.0, 0.5)),
            end: finite_vec2(self.end, Vec2::new(1.0, 0.5)),
            stops: sanitize_stops(&self.stops),
            spread: self.spread,
            transform: sanitize_transform(self.transform),
        }
    }

    pub fn sample(&self, t: f32) -> Rgba {
        sample_stops(&self.stops, t)
    }

    pub fn is_visible(&self) -> bool {
        self.stops.iter().any(|s| s.color.a > 0.001)
    }

    pub fn is_fully_opaque(&self) -> bool {
        !self.stops.is_empty() && self.stops.iter().all(|s| s.color.a >= 0.999)
    }

    pub fn representative_rgba(&self) -> Rgba {
        self.stops
            .first()
            .map(|s| s.color)
            .unwrap_or(Rgba::TRANSPARENT)
    }

    pub fn reversed(&self) -> Self {
        Self {
            start: self.start,
            end: self.end,
            stops: reverse_stops(&self.stops),
            spread: self.spread,
            transform: self.transform,
        }
    }
}

/// Multi-stop radial gradient in normalized `[0..1] × [0..1]` local path space.
#[derive(Clone, Debug, PartialEq)]
pub struct RadialGradient {
    pub center: Vec2,
    pub radius: f32,
    pub focal: Vec2,
    pub focal_radius: f32,
    pub stops: Vec<GradientStop>,
    pub spread: GradientSpread,
    /// Optional 2D affine `[sx, ky, kx, sy, tx, ty]` in normalized space (used for ellipses/skew).
    pub transform: Option<[f32; 6]>,
}

impl RadialGradient {
    pub fn new(center: Vec2, radius: f32, stops: Vec<GradientStop>) -> Self {
        let center = finite_vec2(center, Vec2::new(0.5, 0.5));
        Self {
            center,
            radius,
            focal: center,
            focal_radius: 0.0,
            stops,
            spread: GradientSpread::Pad,
            transform: None,
        }
        .sanitized()
    }

    pub fn centered(stops: Vec<GradientStop>) -> Self {
        Self::new(Vec2::new(0.5, 0.5), 0.5, stops)
    }

    pub fn sanitized(&self) -> Self {
        let center = finite_vec2(self.center, Vec2::new(0.5, 0.5));
        let radius = if self.radius.is_finite() {
            self.radius.max(0.0)
        } else {
            0.5
        };
        let focal = finite_vec2(self.focal, center);
        let focal_radius = if self.focal_radius.is_finite() {
            self.focal_radius.max(0.0)
        } else {
            0.0
        };
        Self {
            center,
            radius,
            focal,
            focal_radius,
            stops: sanitize_stops(&self.stops),
            spread: self.spread,
            transform: sanitize_transform(self.transform),
        }
    }

    pub fn sample(&self, t: f32) -> Rgba {
        sample_stops(&self.stops, t)
    }

    pub fn is_visible(&self) -> bool {
        self.stops.iter().any(|s| s.color.a > 0.001)
    }

    pub fn is_fully_opaque(&self) -> bool {
        !self.stops.is_empty() && self.stops.iter().all(|s| s.color.a >= 0.999)
    }

    pub fn representative_rgba(&self) -> Rgba {
        self.stops
            .first()
            .map(|s| s.color)
            .unwrap_or(Rgba::TRANSPARENT)
    }

    pub fn reversed(&self) -> Self {
        Self {
            center: self.center,
            radius: self.radius,
            focal: self.focal,
            focal_radius: self.focal_radius,
            stops: reverse_stops(&self.stops),
            spread: self.spread,
            transform: self.transform,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct RadialGradientWire {
    center: [f32; 2],
    radius: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    focal: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    focal_radius: f32,
    stops: Vec<GradientStop>,
    #[serde(default, skip_serializing_if = "GradientSpread::is_default")]
    spread: GradientSpread,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transform: Option<[f32; 6]>,
}

fn is_zero_f32(v: &f32) -> bool {
    v.abs() <= 1e-6
}

fn radial_to_wire(g: &RadialGradient) -> RadialGradientWire {
    let focal = ((g.focal.x - g.center.x).abs() > 1e-6 || (g.focal.y - g.center.y).abs() > 1e-6)
        .then_some([g.focal.x, g.focal.y]);
    RadialGradientWire {
        center: [g.center.x, g.center.y],
        radius: g.radius,
        focal,
        focal_radius: g.focal_radius,
        stops: g.stops.clone(),
        spread: g.spread,
        transform: sanitize_transform(g.transform),
    }
}

fn radial_from_wire(w: RadialGradientWire) -> RadialGradient {
    let center = Vec2::new(w.center[0], w.center[1]);
    let focal = w
        .focal
        .map(|f| Vec2::new(f[0], f[1]))
        .unwrap_or(center);
    RadialGradient {
        center,
        radius: w.radius,
        focal,
        focal_radius: w.focal_radius,
        stops: w.stops,
        spread: w.spread,
        transform: w.transform,
    }
    .sanitized()
}

impl Serialize for RadialGradient {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        radial_to_wire(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RadialGradient {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        RadialGradientWire::deserialize(deserializer).map(radial_from_wire)
    }
}

/// Minimum number of control points in a [`FreeformGradient`].
pub const MIN_FREEFORM_POINTS: usize = 2;
/// Maximum number of control points in a [`FreeformGradient`].
pub const MAX_FREEFORM_POINTS: usize = 16;
/// Default IDW falloff exponent for [`FreeformGradient`].
pub const DEFAULT_FREEFORM_FALLOFF: f32 = 2.0;
/// Minimum allowed IDW falloff exponent (softer, broader blending).
pub const MIN_FREEFORM_FALLOFF: f32 = 0.5;
/// Maximum allowed IDW falloff exponent (tighter, more localized color spots).
pub const MAX_FREEFORM_FALLOFF: f32 = 6.0;

pub(crate) fn default_freeform_falloff() -> f32 {
    DEFAULT_FREEFORM_FALLOFF
}

pub(crate) fn is_default_freeform_falloff(v: &f32) -> bool {
    (*v - DEFAULT_FREEFORM_FALLOFF).abs() <= 1e-6
}

fn default_one_f32() -> f32 {
    1.0
}

fn is_one_f32(v: &f32) -> bool {
    (*v - 1.0).abs() <= 1e-6
}

fn apply_spread(t: f32, spread: GradientSpread) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    match spread {
        GradientSpread::Pad => t.clamp(0.0, 1.0),
        GradientSpread::Repeat => t.rem_euclid(1.0),
        GradientSpread::Reflect => {
            let u = t.rem_euclid(2.0);
            if u > 1.0 { 2.0 - u } else { u }
        }
    }
}

/// Multi-stop conic (angle sweep) gradient in normalized `[0..1] × [0..1]` local path space.
#[derive(Clone, Debug, PartialEq)]
pub struct ConicGradient {
    pub center: Vec2,
    /// Starting angle in degrees (`0°` points along `+X`, clockwise in Y-down space).
    pub angle: f32,
    pub stops: Vec<GradientStop>,
    pub spread: GradientSpread,
    /// Optional 2D affine `[sx, ky, kx, sy, tx, ty]` in normalized space.
    pub transform: Option<[f32; 6]>,
}

impl ConicGradient {
    pub fn new(center: Vec2, angle: f32, stops: Vec<GradientStop>) -> Self {
        Self {
            center,
            angle,
            stops,
            spread: GradientSpread::Pad,
            transform: None,
        }
        .sanitized()
    }

    pub fn centered(angle: f32, stops: Vec<GradientStop>) -> Self {
        Self::new(Vec2::new(0.5, 0.5), angle, stops)
    }

    pub fn sanitized(&self) -> Self {
        Self {
            center: finite_vec2(self.center, Vec2::new(0.5, 0.5)),
            angle: if self.angle.is_finite() {
                self.angle.rem_euclid(360.0)
            } else {
                0.0
            },
            stops: sanitize_stops(&self.stops),
            spread: self.spread,
            transform: sanitize_transform(self.transform),
        }
    }

    pub fn sample(&self, t: f32) -> Rgba {
        sample_stops(&self.stops, t)
    }

    /// Evaluates the conic gradient at normalized coordinate `p`.
    pub fn eval_at(&self, p: Vec2) -> Rgba {
        let dx = p.x - self.center.x;
        let dy = p.y - self.center.y;
        let theta = dy.atan2(dx) - self.angle.to_radians();
        let t = theta.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        sample_stops(&self.stops, apply_spread(t, self.spread))
    }

    pub fn is_visible(&self) -> bool {
        self.stops.iter().any(|s| s.color.a > 0.001)
    }

    pub fn is_fully_opaque(&self) -> bool {
        !self.stops.is_empty() && self.stops.iter().all(|s| s.color.a >= 0.999)
    }

    pub fn representative_rgba(&self) -> Rgba {
        self.stops
            .first()
            .map(|s| s.color)
            .unwrap_or(Rgba::TRANSPARENT)
    }

    pub fn reversed(&self) -> Self {
        Self {
            center: self.center,
            angle: self.angle,
            stops: reverse_stops(&self.stops),
            spread: self.spread,
            transform: self.transform,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ConicGradientWire {
    center: [f32; 2],
    #[serde(default)]
    angle: f32,
    stops: Vec<GradientStop>,
    #[serde(default, skip_serializing_if = "GradientSpread::is_default")]
    spread: GradientSpread,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transform: Option<[f32; 6]>,
}

fn conic_to_wire(g: &ConicGradient) -> ConicGradientWire {
    ConicGradientWire {
        center: [g.center.x, g.center.y],
        angle: g.angle,
        stops: g.stops.clone(),
        spread: g.spread,
        transform: sanitize_transform(g.transform),
    }
}

fn conic_from_wire(w: ConicGradientWire) -> ConicGradient {
    ConicGradient {
        center: Vec2::new(w.center[0], w.center[1]),
        angle: w.angle,
        stops: w.stops,
        spread: w.spread,
        transform: w.transform,
    }
    .sanitized()
}

impl Serialize for ConicGradient {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        conic_to_wire(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ConicGradient {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ConicGradientWire::deserialize(deserializer).map(conic_from_wire)
    }
}

/// Multi-stop diamond (rotated L₁ distance) gradient in normalized `[0..1] × [0..1]` local path space.
#[derive(Clone, Debug, PartialEq)]
pub struct DiamondGradient {
    pub center: Vec2,
    pub radius: f32,
    /// Rotation angle in degrees.
    pub angle: f32,
    pub stops: Vec<GradientStop>,
    pub spread: GradientSpread,
    /// Optional 2D affine `[sx, ky, kx, sy, tx, ty]` in normalized space.
    pub transform: Option<[f32; 6]>,
}

impl DiamondGradient {
    pub fn new(center: Vec2, radius: f32, angle: f32, stops: Vec<GradientStop>) -> Self {
        Self {
            center,
            radius,
            angle,
            stops,
            spread: GradientSpread::Pad,
            transform: None,
        }
        .sanitized()
    }

    pub fn centered(stops: Vec<GradientStop>) -> Self {
        Self::new(Vec2::new(0.5, 0.5), 0.5, 0.0, stops)
    }

    pub fn sanitized(&self) -> Self {
        Self {
            center: finite_vec2(self.center, Vec2::new(0.5, 0.5)),
            radius: if self.radius.is_finite() {
                self.radius.max(1e-4)
            } else {
                0.5
            },
            angle: if self.angle.is_finite() {
                self.angle.rem_euclid(360.0)
            } else {
                0.0
            },
            stops: sanitize_stops(&self.stops),
            spread: self.spread,
            transform: sanitize_transform(self.transform),
        }
    }

    pub fn sample(&self, t: f32) -> Rgba {
        sample_stops(&self.stops, t)
    }

    /// Evaluates the diamond gradient at normalized coordinate `p`.
    pub fn eval_at(&self, p: Vec2) -> Rgba {
        let dx = p.x - self.center.x;
        let dy = p.y - self.center.y;
        let rad = -self.angle.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let rx = dx * cos_a - dy * sin_a;
        let ry = dx * sin_a + dy * cos_a;
        let t = (rx.abs() + ry.abs()) / self.radius.max(1e-4);
        sample_stops(&self.stops, apply_spread(t, self.spread))
    }

    pub fn is_visible(&self) -> bool {
        self.stops.iter().any(|s| s.color.a > 0.001)
    }

    pub fn is_fully_opaque(&self) -> bool {
        !self.stops.is_empty() && self.stops.iter().all(|s| s.color.a >= 0.999)
    }

    pub fn representative_rgba(&self) -> Rgba {
        self.stops
            .first()
            .map(|s| s.color)
            .unwrap_or(Rgba::TRANSPARENT)
    }

    pub fn reversed(&self) -> Self {
        Self {
            center: self.center,
            radius: self.radius,
            angle: self.angle,
            stops: reverse_stops(&self.stops),
            spread: self.spread,
            transform: self.transform,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct DiamondGradientWire {
    center: [f32; 2],
    radius: f32,
    #[serde(default)]
    angle: f32,
    stops: Vec<GradientStop>,
    #[serde(default, skip_serializing_if = "GradientSpread::is_default")]
    spread: GradientSpread,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transform: Option<[f32; 6]>,
}

fn diamond_to_wire(g: &DiamondGradient) -> DiamondGradientWire {
    DiamondGradientWire {
        center: [g.center.x, g.center.y],
        radius: g.radius,
        angle: g.angle,
        stops: g.stops.clone(),
        spread: g.spread,
        transform: sanitize_transform(g.transform),
    }
}

fn diamond_from_wire(w: DiamondGradientWire) -> DiamondGradient {
    DiamondGradient {
        center: Vec2::new(w.center[0], w.center[1]),
        radius: w.radius,
        angle: w.angle,
        stops: w.stops,
        spread: w.spread,
        transform: w.transform,
    }
    .sanitized()
}

impl Serialize for DiamondGradient {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        diamond_to_wire(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DiamondGradient {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DiamondGradientWire::deserialize(deserializer).map(diamond_from_wire)
    }
}

/// One color control point inside a [`FreeformGradient`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeformPoint {
    pub pos: Vec2,
    pub color: Rgba,
    /// Relative influence radius multiplier (`0.1..=4.0`, default `1.0`).
    pub spread: f32,
}

impl FreeformPoint {
    pub fn new(pos: Vec2, color: Rgba) -> Self {
        Self {
            pos: finite_vec2(pos, Vec2::new(0.5, 0.5)),
            color: clamp_rgba(color),
            spread: 1.0,
        }
    }

    pub fn with_spread(mut self, spread: f32) -> Self {
        self.spread = if spread.is_finite() {
            spread.clamp(0.1, 4.0)
        } else {
            1.0
        };
        self
    }

    pub fn sanitized(self) -> Self {
        Self {
            pos: finite_vec2(self.pos, Vec2::new(0.5, 0.5)),
            color: clamp_rgba(self.color),
            spread: if self.spread.is_finite() {
                self.spread.clamp(0.1, 4.0)
            } else {
                1.0
            },
        }
    }
}

#[derive(Serialize, Deserialize)]
struct FreeformPointWire {
    pos: [f32; 2],
    color: Rgba,
    #[serde(default = "default_one_f32", skip_serializing_if = "is_one_f32")]
    spread: f32,
}

impl Serialize for FreeformPoint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FreeformPointWire {
            pos: [self.pos.x, self.pos.y],
            color: self.color,
            spread: self.spread,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FreeformPoint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let w = FreeformPointWire::deserialize(deserializer)?;
        Ok(Self {
            pos: Vec2::new(w.pos[0], w.pos[1]),
            color: w.color,
            spread: w.spread,
        }
        .sanitized())
    }
}

/// Scatter-point freeform gradient blended with smooth inverse-distance weighting.
#[derive(Clone, Debug, PartialEq)]
pub struct FreeformGradient {
    pub points: Vec<FreeformPoint>,
    /// IDW falloff exponent (`0.5..=6.0`, default `2.0`). Lower values blend more broadly.
    pub falloff: f32,
    /// Optional 2D affine `[sx, ky, kx, sy, tx, ty]` in normalized space.
    pub transform: Option<[f32; 6]>,
}

impl FreeformGradient {
    pub fn new(points: Vec<FreeformPoint>) -> Self {
        Self {
            points,
            falloff: DEFAULT_FREEFORM_FALLOFF,
            transform: None,
        }
        .sanitized()
    }

    /// Sets the IDW falloff exponent (clamped to `0.5..=6.0`).
    pub fn with_falloff(mut self, falloff: f32) -> Self {
        self.falloff = if falloff.is_finite() {
            falloff.clamp(MIN_FREEFORM_FALLOFF, MAX_FREEFORM_FALLOFF)
        } else {
            DEFAULT_FREEFORM_FALLOFF
        };
        self
    }

    pub fn default_four_corner() -> Self {
        Self::new(vec![
            FreeformPoint::new(Vec2::new(0.2, 0.2), Rgba::new(1.0, 1.0, 1.0, 1.0)),
            FreeformPoint::new(Vec2::new(0.8, 0.2), Rgba::new(0.55, 0.55, 0.55, 1.0)),
            FreeformPoint::new(Vec2::new(0.2, 0.8), Rgba::new(0.08, 0.08, 0.08, 1.0)),
            FreeformPoint::new(Vec2::new(0.8, 0.8), Rgba::new(0.25, 0.25, 0.25, 1.0)),
        ])
    }

    pub fn sanitized(&self) -> Self {
        let mut points: Vec<FreeformPoint> = self
            .points
            .iter()
            .copied()
            .map(FreeformPoint::sanitized)
            .take(MAX_FREEFORM_POINTS)
            .collect();
        if points.is_empty() {
            points.push(FreeformPoint::new(
                Vec2::new(0.25, 0.25),
                Rgba::new(1.0, 1.0, 1.0, 1.0),
            ));
        }
        if points.len() < MIN_FREEFORM_POINTS {
            let first = points[0];
            points.push(FreeformPoint::new(Vec2::new(0.75, 0.75), first.color));
        }
        let falloff = if self.falloff.is_finite() {
            self.falloff.clamp(MIN_FREEFORM_FALLOFF, MAX_FREEFORM_FALLOFF)
        } else {
            DEFAULT_FREEFORM_FALLOFF
        };
        Self {
            points,
            falloff,
            transform: sanitize_transform(self.transform),
        }
    }

    /// Evaluates the smooth inverse-distance weighted blend at normalized coordinate `p`.
    pub fn eval_at(&self, p: Vec2) -> Rgba {
        if self.points.is_empty() {
            return Rgba::TRANSPARENT;
        }
        let falloff = f64::from(
            if self.falloff.is_finite() {
                self.falloff.clamp(MIN_FREEFORM_FALLOFF, MAX_FREEFORM_FALLOFF)
            } else {
                DEFAULT_FREEFORM_FALLOFF
            },
        );
        let mut sum_w = 0.0_f64;
        let mut sum_r = 0.0_f64;
        let mut sum_g = 0.0_f64;
        let mut sum_b = 0.0_f64;
        let mut sum_a = 0.0_f64;
        for pt in &self.points {
            let dx = f64::from(p.x - pt.pos.x);
            let dy = f64::from(p.y - pt.pos.y);
            let s = f64::from(pt.spread.clamp(0.1, 4.0));
            let d2 = (dx * dx + dy * dy) / (s * s);
            let t = d2 + 1e-4;
            let w = if (falloff - 2.0).abs() <= 1e-6 {
                1.0 / (t * t)
            } else {
                t.powf(-falloff)
            };
            let a = f64::from(pt.color.a.clamp(0.0, 1.0));
            sum_w += w;
            sum_r += w * f64::from(pt.color.r) * a;
            sum_g += w * f64::from(pt.color.g) * a;
            sum_b += w * f64::from(pt.color.b) * a;
            sum_a += w * a;
        }
        if !sum_w.is_finite() || sum_w <= 0.0 {
            return Rgba::TRANSPARENT;
        }
        let a = (sum_a / sum_w).clamp(0.0, 1.0);
        if a <= 1e-6 {
            return Rgba::TRANSPARENT;
        }
        let r = (sum_r / sum_a).clamp(0.0, 1.0);
        let g = (sum_g / sum_a).clamp(0.0, 1.0);
        let b = (sum_b / sum_a).clamp(0.0, 1.0);
        Rgba::new(r as f32, g as f32, b as f32, a as f32)
    }

    pub fn is_visible(&self) -> bool {
        self.points.iter().any(|p| p.color.a > 0.001)
    }

    pub fn is_fully_opaque(&self) -> bool {
        !self.points.is_empty() && self.points.iter().all(|p| p.color.a >= 0.999)
    }

    pub fn representative_rgba(&self) -> Rgba {
        self.points
            .first()
            .map(|p| p.color)
            .unwrap_or(Rgba::TRANSPARENT)
    }
}

#[derive(Serialize, Deserialize)]
struct FreeformGradientWire {
    points: Vec<FreeformPoint>,
    #[serde(
        default = "default_freeform_falloff",
        skip_serializing_if = "is_default_freeform_falloff"
    )]
    falloff: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transform: Option<[f32; 6]>,
}

fn freeform_to_wire(g: &FreeformGradient) -> FreeformGradientWire {
    FreeformGradientWire {
        points: g.points.clone(),
        falloff: g.falloff,
        transform: sanitize_transform(g.transform),
    }
}

fn freeform_from_wire(w: FreeformGradientWire) -> FreeformGradient {
    FreeformGradient {
        points: w.points,
        falloff: w.falloff,
        transform: w.transform,
    }
    .sanitized()
}

impl Serialize for FreeformGradient {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        freeform_to_wire(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FreeformGradient {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        FreeformGradientWire::deserialize(deserializer).map(freeform_from_wire)
    }
}

/// Fill or stroke paint: solid color, or linear/radial/conic/diamond/freeform gradient.
///
/// Serializes `Paint::Solid(rgba)` as `{ "r", "g", "b", "a" }` so existing JSON
/// configs and `.duckx` files remain backward-compatible.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Solid(Rgba),
    Linear(LinearGradient),
    Radial(RadialGradient),
    Conic(ConicGradient),
    Diamond(DiamondGradient),
    Freeform(FreeformGradient),
}

impl Default for Paint {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

impl From<Rgba> for Paint {
    fn from(color: Rgba) -> Self {
        Self::Solid(color)
    }
}

impl From<LinearGradient> for Paint {
    fn from(gradient: LinearGradient) -> Self {
        Self::Linear(gradient)
    }
}

impl From<RadialGradient> for Paint {
    fn from(gradient: RadialGradient) -> Self {
        Self::Radial(gradient)
    }
}

impl From<ConicGradient> for Paint {
    fn from(gradient: ConicGradient) -> Self {
        Self::Conic(gradient)
    }
}

impl From<DiamondGradient> for Paint {
    fn from(gradient: DiamondGradient) -> Self {
        Self::Diamond(gradient)
    }
}

impl From<FreeformGradient> for Paint {
    fn from(gradient: FreeformGradient) -> Self {
        Self::Freeform(gradient)
    }
}

impl Paint {
    pub const TRANSPARENT: Self = Self::Solid(Rgba::TRANSPARENT);
    pub const BLACK: Self = Self::Solid(Rgba::BLACK);

    pub const fn solid(color: Rgba) -> Self {
        Self::Solid(color)
    }

    pub fn as_solid(&self) -> Option<Rgba> {
        match self {
            Self::Solid(c) => Some(*c),
            _ => None,
        }
    }

    pub fn as_linear(&self) -> Option<&LinearGradient> {
        match self {
            Self::Linear(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_radial(&self) -> Option<&RadialGradient> {
        match self {
            Self::Radial(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_conic(&self) -> Option<&ConicGradient> {
        match self {
            Self::Conic(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_diamond(&self) -> Option<&DiamondGradient> {
        match self {
            Self::Diamond(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_freeform(&self) -> Option<&FreeformGradient> {
        match self {
            Self::Freeform(g) => Some(g),
            _ => None,
        }
    }

    pub fn is_solid(&self) -> bool {
        matches!(self, Self::Solid(_))
    }

    pub fn is_gradient(&self) -> bool {
        !self.is_solid()
    }

    pub fn is_visible(&self) -> bool {
        match self {
            Self::Solid(c) => c.a > 0.001,
            Self::Linear(g) => g.is_visible(),
            Self::Radial(g) => g.is_visible(),
            Self::Conic(g) => g.is_visible(),
            Self::Diamond(g) => g.is_visible(),
            Self::Freeform(g) => g.is_visible(),
        }
    }

    pub fn is_fully_opaque(&self) -> bool {
        match self {
            Self::Solid(c) => c.a >= 0.999,
            Self::Linear(g) => g.is_fully_opaque(),
            Self::Radial(g) => g.is_fully_opaque(),
            Self::Conic(g) => g.is_fully_opaque(),
            Self::Diamond(g) => g.is_fully_opaque(),
            Self::Freeform(g) => g.is_fully_opaque(),
        }
    }

    /// Returns the solid color, or the first stop/point color for gradients.
    pub fn representative_rgba(&self) -> Rgba {
        match self {
            Self::Solid(c) => *c,
            Self::Linear(g) => g.representative_rgba(),
            Self::Radial(g) => g.representative_rgba(),
            Self::Conic(g) => g.representative_rgba(),
            Self::Diamond(g) => g.representative_rgba(),
            Self::Freeform(g) => g.representative_rgba(),
        }
    }

    pub fn sanitized(&self) -> Self {
        match self {
            Self::Solid(c) => Self::Solid(clamp_rgba(*c)),
            Self::Linear(g) => Self::Linear(g.sanitized()),
            Self::Radial(g) => Self::Radial(g.sanitized()),
            Self::Conic(g) => Self::Conic(g.sanitized()),
            Self::Diamond(g) => Self::Diamond(g.sanitized()),
            Self::Freeform(g) => Self::Freeform(g.sanitized()),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum GradientSerde {
    Linear {
        start: [f32; 2],
        end: [f32; 2],
        stops: Vec<GradientStop>,
        #[serde(default, skip_serializing_if = "GradientSpread::is_default")]
        spread: GradientSpread,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transform: Option<[f32; 6]>,
    },
    Radial(RadialGradientWire),
    Conic(ConicGradientWire),
    Diamond(DiamondGradientWire),
    Freeform(FreeformGradientWire),
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum PaintSerde {
    Solid(Rgba),
    Gradient(GradientSerde),
}

impl Serialize for Paint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Solid(c) => PaintSerde::Solid(*c),
            Self::Linear(g) => PaintSerde::Gradient(GradientSerde::Linear {
                start: [g.start.x, g.start.y],
                end: [g.end.x, g.end.y],
                stops: g.stops.clone(),
                spread: g.spread,
                transform: sanitize_transform(g.transform),
            }),
            Self::Radial(g) => PaintSerde::Gradient(GradientSerde::Radial(radial_to_wire(g))),
            Self::Conic(g) => PaintSerde::Gradient(GradientSerde::Conic(conic_to_wire(g))),
            Self::Diamond(g) => PaintSerde::Gradient(GradientSerde::Diamond(diamond_to_wire(g))),
            Self::Freeform(g) => PaintSerde::Gradient(GradientSerde::Freeform(freeform_to_wire(g))),
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Paint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match PaintSerde::deserialize(deserializer)? {
            PaintSerde::Solid(c) => Ok(Self::Solid(clamp_rgba(c))),
            PaintSerde::Gradient(GradientSerde::Linear {
                start,
                end,
                stops,
                spread,
                transform,
            }) => Ok(Self::Linear(
                LinearGradient {
                    start: Vec2::new(start[0], start[1]),
                    end: Vec2::new(end[0], end[1]),
                    stops,
                    spread,
                    transform,
                }
                .sanitized(),
            )),
            PaintSerde::Gradient(GradientSerde::Radial(w)) => {
                Ok(Self::Radial(radial_from_wire(w)))
            }
            PaintSerde::Gradient(GradientSerde::Conic(w)) => Ok(Self::Conic(conic_from_wire(w))),
            PaintSerde::Gradient(GradientSerde::Diamond(w)) => {
                Ok(Self::Diamond(diamond_from_wire(w)))
            }
            PaintSerde::Gradient(GradientSerde::Freeform(w)) => {
                Ok(Self::Freeform(freeform_from_wire(w)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red() -> Rgba {
        Rgba::new(1.0, 0.0, 0.0, 1.0)
    }

    fn blue() -> Rgba {
        Rgba::new(0.0, 0.0, 1.0, 1.0)
    }

    #[test]
    fn linear_from_angle_round_trips_cardinal_and_diagonal_angles() {
        for angle in [0.0_f32, 45.0, 90.0, 135.0, 180.0, 270.0] {
            let grad = LinearGradient::from_angle(
                angle,
                vec![
                    GradientStop::new(0.0, red()),
                    GradientStop::new(1.0, blue()),
                ],
            );
            let got = grad.angle_degrees();
            let diff = ((got - angle + 540.0) % 360.0) - 180.0;
            assert!(
                diff.abs() < 0.05,
                "angle {angle} round-tripped to {got} (diff {diff})"
            );
        }
        let deg90 = LinearGradient::from_angle(90.0, vec![]);
        assert!((deg90.start.x - 0.0).abs() < 1e-4 && (deg90.start.y - 0.5).abs() < 1e-4);
        assert!((deg90.end.x - 1.0).abs() < 1e-4 && (deg90.end.y - 0.5).abs() < 1e-4);

        let deg135 = LinearGradient::from_angle(135.0, vec![]);
        assert!((deg135.start.x - 0.0).abs() < 1e-4 && (deg135.start.y - 0.0).abs() < 1e-4);
        assert!((deg135.end.x - 1.0).abs() < 1e-4 && (deg135.end.y - 1.0).abs() < 1e-4);
    }

    #[test]
    fn sanitized_normalizes_stops_non_finite_and_identity_transform() {
        let g = LinearGradient {
            start: Vec2::new(f32::NAN, 0.0),
            end: Vec2::new(1.0, f32::INFINITY),
            stops: vec![GradientStop::new(1.5, red())],
            spread: GradientSpread::Repeat,
            transform: Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        }
        .sanitized();
        assert_eq!(g.start, Vec2::new(0.0, 0.5));
        assert_eq!(g.end, Vec2::new(1.0, 0.5));
        assert_eq!(g.stops.len(), 2);
        assert_eq!(g.stops[0].offset, 0.0);
        assert_eq!(g.stops[1].offset, 1.0);
        assert_eq!(g.transform, None);

        let unsorted = LinearGradient::new(
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            vec![
                GradientStop::new(0.8, blue()),
                GradientStop::new(0.2, red()),
            ],
        );
        assert_eq!(unsorted.stops[0].offset, 0.2);
        assert_eq!(unsorted.stops[0].color, red());
        assert_eq!(unsorted.stops[1].offset, 0.8);
        assert_eq!(unsorted.stops[1].color, blue());

        let r = RadialGradient {
            center: Vec2::new(0.5, 0.5),
            radius: -2.0,
            focal: Vec2::new(f32::NAN, 0.0),
            focal_radius: -1.0,
            stops: vec![],
            spread: GradientSpread::Reflect,
            transform: Some([1.0, 0.0, 0.0, f32::NAN, 0.0, 0.0]),
        }
        .sanitized();
        assert_eq!(r.radius, 0.0);
        assert_eq!(r.focal, r.center);
        assert_eq!(r.focal_radius, 0.0);
        assert_eq!(r.stops.len(), 2);
        assert_eq!(r.transform, None);
    }

    #[test]
    fn sample_and_visibility_helpers_work_for_rgb_and_alpha() {
        let g = LinearGradient::new(
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            vec![
                GradientStop::new(0.0, Rgba::new(1.0, 0.0, 0.0, 1.0)),
                GradientStop::new(1.0, Rgba::new(0.0, 0.0, 1.0, 0.0)),
            ],
        );
        let mid = g.sample(0.5);
        assert!((mid.r - 0.5).abs() < 1e-4);
        assert!((mid.b - 0.5).abs() < 1e-4);
        assert!((mid.a - 0.5).abs() < 1e-4);

        let p = Paint::Linear(g);
        assert!(p.is_visible());
        assert!(!p.is_fully_opaque());
        assert!(p.is_gradient());
        assert_eq!(p.representative_rgba(), red());

        let opaque = Paint::Linear(LinearGradient::from_angle(
            0.0,
            vec![
                GradientStop::new(0.0, red()),
                GradientStop::new(1.0, blue()),
            ],
        ));
        assert!(opaque.is_visible());
        assert!(opaque.is_fully_opaque());

        let hidden = Paint::Radial(RadialGradient::centered(vec![
            GradientStop::new(0.0, Rgba::TRANSPARENT),
            GradientStop::new(1.0, Rgba::TRANSPARENT),
        ]));
        assert!(!hidden.is_visible());
        assert!(!hidden.is_fully_opaque());
    }

    #[test]
    fn paint_serde_round_trips_legacy_solid_linear_and_radial() {
        let solid = Paint::Solid(Rgba::new(0.25, 0.5, 0.75, 1.0));
        let solid_json = serde_json::to_string(&solid).unwrap();
        assert_eq!(solid_json, r#"{"r":0.25,"g":0.5,"b":0.75,"a":1.0}"#);
        let parsed_solid: Paint = serde_json::from_str(&solid_json).unwrap();
        assert_eq!(parsed_solid, solid);

        let linear = Paint::Linear(LinearGradient {
            start: Vec2::new(0.0, 0.0),
            end: Vec2::new(1.0, 1.0),
            stops: vec![
                GradientStop::new(0.0, red()),
                GradientStop::new(1.0, blue()),
            ],
            spread: GradientSpread::Repeat,
            transform: Some([1.2, 0.1, 0.0, 0.9, 0.05, -0.02]),
        });
        let lin_json = serde_json::to_string(&linear).unwrap();
        assert!(lin_json.contains(r#""kind":"linear""#));
        let parsed_lin: Paint = serde_json::from_str(&lin_json).unwrap();
        assert_eq!(parsed_lin, linear);

        let radial_min = Paint::Radial(RadialGradient::centered(vec![
            GradientStop::new(0.0, red()),
            GradientStop::new(1.0, blue()),
        ]));
        let rad_min_json = serde_json::to_string(&radial_min).unwrap();
        assert!(rad_min_json.contains(r#""kind":"radial""#));
        assert!(!rad_min_json.contains(r#""focal""#));
        assert!(!rad_min_json.contains(r#""focal_radius""#));
        assert!(!rad_min_json.contains(r#""spread""#));
        assert!(!rad_min_json.contains(r#""transform""#));
        let parsed_rad_min: Paint = serde_json::from_str(&rad_min_json).unwrap();
        assert_eq!(parsed_rad_min, radial_min);

        let radial_full = Paint::Radial(RadialGradient {
            center: Vec2::new(0.5, 0.5),
            radius: 0.6,
            focal: Vec2::new(0.3, 0.25),
            focal_radius: 0.05,
            stops: vec![
                GradientStop::new(0.0, red()),
                GradientStop::new(0.5, Rgba::new(0.0, 1.0, 0.0, 0.5)),
                GradientStop::new(1.0, blue()),
            ],
            spread: GradientSpread::Reflect,
            transform: Some([1.0, 0.0, 0.0, 0.5, 0.0, 0.25]),
        });
        let rad_full_json = serde_json::to_string(&radial_full).unwrap();
        let parsed_rad_full: Paint = serde_json::from_str(&rad_full_json).unwrap();
        assert_eq!(parsed_rad_full, radial_full);
    }

    #[test]
    fn conic_diamond_and_freeform_eval_and_serde_round_trip() {
        let conic = ConicGradient::centered(
            0.0,
            vec![
                GradientStop::new(0.0, red()),
                GradientStop::new(0.5, blue()),
                GradientStop::new(1.0, red()),
            ],
        );
        let c_right = conic.eval_at(Vec2::new(1.0, 0.5));
        let c_left = conic.eval_at(Vec2::new(0.0, 0.5));
        assert!(c_right.r > 0.95 && c_right.b < 0.05, "{c_right:?}");
        assert!(c_left.b > 0.95 && c_left.r < 0.05, "{c_left:?}");
        let conic_paint = Paint::Conic(conic);
        let conic_json = serde_json::to_string(&conic_paint).unwrap();
        assert!(conic_json.contains(r#""kind":"conic""#));
        assert_eq!(serde_json::from_str::<Paint>(&conic_json).unwrap(), conic_paint);

        let diamond = DiamondGradient::centered(vec![
            GradientStop::new(0.0, red()),
            GradientStop::new(1.0, blue()),
        ]);
        let d_center = diamond.eval_at(Vec2::new(0.5, 0.5));
        let d_edge = diamond.eval_at(Vec2::new(1.0, 0.5));
        let d_corner = diamond.eval_at(Vec2::new(1.0, 1.0));
        assert!(d_center.r > 0.99, "{d_center:?}");
        assert!(d_edge.b > 0.99, "{d_edge:?}");
        assert!(d_corner.b > 0.99, "{d_corner:?}");
        let diamond_paint = Paint::Diamond(diamond);
        let diamond_json = serde_json::to_string(&diamond_paint).unwrap();
        assert!(diamond_json.contains(r#""kind":"diamond""#));
        assert_eq!(
            serde_json::from_str::<Paint>(&diamond_json).unwrap(),
            diamond_paint
        );

        let freeform = FreeformGradient::new(vec![
            FreeformPoint::new(Vec2::new(0.0, 0.5), red()),
            FreeformPoint::new(Vec2::new(1.0, 0.5), blue()).with_spread(1.5),
        ]);
        let f_left = freeform.eval_at(Vec2::new(0.0, 0.5));
        let f_right = freeform.eval_at(Vec2::new(1.0, 0.5));
        assert!(f_left.r > 0.99 && f_left.b < 0.01, "{f_left:?}");
        assert!(f_right.b > 0.99 && f_right.r < 0.01, "{f_right:?}");
        let ff_paint = Paint::Freeform(freeform);
        let ff_json = serde_json::to_string(&ff_paint).unwrap();
        assert!(ff_json.contains(r#""kind":"freeform""#));
        assert_eq!(serde_json::from_str::<Paint>(&ff_json).unwrap(), ff_paint);

        // Sanitize pads < 2 points to MIN_FREEFORM_POINTS.
        let single = FreeformGradient::new(vec![FreeformPoint::new(Vec2::new(0.3, 0.3), red())]);
        assert_eq!(single.points.len(), MIN_FREEFORM_POINTS);
        assert_eq!(single.falloff, DEFAULT_FREEFORM_FALLOFF);
    }

    #[test]
    fn hex_rgba_deserializes_in_paint_and_freeform_falloff_round_trips() {
        let short: Rgba = serde_json::from_str(r##""#f80""##).unwrap();
        assert!((short.r - 1.0).abs() < 1e-4 && (short.g - 0x88 as f32 / 255.0).abs() < 1e-4);
        assert!((short.b - 0.0).abs() < 1e-4 && (short.a - 1.0).abs() < 1e-4);

        let short_a: Rgba = serde_json::from_str(r##""#f808""##).unwrap();
        assert!((short_a.a - 0x88 as f32 / 255.0).abs() < 1e-4);

        let full: Rgba = serde_json::from_str(r##""#ff763880""##).unwrap();
        assert!((full.r - 1.0).abs() < 1e-4 && (full.a - 0x80 as f32 / 255.0).abs() < 1e-4);

        assert!(serde_json::from_str::<Rgba>(r##""ff7638""##).is_err());
        assert!(serde_json::from_str::<Rgba>(r##""#xyz""##).is_err());
        // Serialization remains canonical `{r, g, b, a}`.
        let encoded = serde_json::to_value(short).unwrap();
        assert!(encoded.is_object() && encoded.get("r").is_some() && encoded.get("a").is_some());

        // Hex colors work in Paint::Solid and FreeformGradient points; custom falloff round-trips.
        let paint: Paint = serde_json::from_str(
            r##"{"kind":"freeform","falloff":1.0,"points":[{"pos":[0.1,0.5],"color":"#ff0000"},{"pos":[0.9,0.5],"color":"#0000ff"}]}"##,
        )
        .unwrap();
        let ff = paint.as_freeform().expect("freeform paint");
        assert!((ff.falloff - 1.0).abs() < 1e-5);
        let serialized = serde_json::to_string(&paint).unwrap();
        assert!(serialized.contains(r#""falloff":1.0"#));
        let round_tripped: Paint = serde_json::from_str(&serialized).unwrap();
        assert_eq!(round_tripped, paint);

        // Lower falloff blends more broadly toward the second color near the first point.
        let soft = FreeformGradient::new(ff.points.clone()).with_falloff(0.8);
        let sharp = FreeformGradient::new(ff.points.clone()).with_falloff(4.5);
        let soft_sample = soft.eval_at(Vec2::new(0.25, 0.5));
        let sharp_sample = sharp.eval_at(Vec2::new(0.25, 0.5));
        assert!(
            soft_sample.b > sharp_sample.b,
            "expected soft ({soft_sample:?}) to blend more blue than sharp ({sharp_sample:?})"
        );
    }
}
