//! Object payloads (ROADMAP 2.2).
//!
//! A payload is the kind-specific record. Image bytes and text strings stay
//! behind shared handles ([`crate::AssetId`] and [`std::sync::Arc`]) so a
//! history step does not clone the buffer.

use std::sync::Arc;

use crate::AssetId;
use crate::math::Vec2;

/// Straight sRGB color in `0..=1`. Core has no theme type of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

/// Horizontal alignment of a text object's lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "left" => Some(Self::Left),
            "center" => Some(Self::Center),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

/// Cubic Bézier control, stored as an offset from its anchor.
///
/// `None` is a corner: the handle sits on the anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathPoint {
    pub anchor: Vec2,
    pub handle_in: Option<Vec2>,
    pub handle_out: Option<Vec2>,
}

/// One cubic path in local space. `translation` on the object is the origin.
///
/// Fresh constructors place anchors in `0..width` by `0..height`. A path with
/// fewer than two points is rejected when the document stores it.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorPath {
    pub points: Vec<PathPoint>,
    pub closed: bool,
}

/// Quarter-circle cubic constant. Four of these cubics approximate an ellipse.
const KAPPA: f32 = 0.5522847498;

impl PathPoint {
    pub fn corner(anchor: Vec2) -> Self {
        Self {
            anchor,
            handle_in: None,
            handle_out: None,
        }
    }

    /// Anchor plus each handle that is actually off the anchor.
    pub fn samples(self) -> impl Iterator<Item = Vec2> {
        let anchor = self.anchor;
        [self.handle_in, self.handle_out]
            .into_iter()
            .flatten()
            .map(move |offset| Vec2::new(anchor.x + offset.x, anchor.y + offset.y))
            .chain(std::iter::once(anchor))
    }
}

impl VectorPath {
    /// `None` when `points` has fewer than two anchors.
    pub fn try_new(points: Vec<PathPoint>, closed: bool) -> Option<Self> {
        if points.len() < 2 {
            return None;
        }
        Some(Self { points, closed })
    }

    /// Sharp box when `corner_radius` is 0. A positive radius bakes quarter-circle cubics.
    ///
    /// The radius is clamped to half the short side so old files keep a rounded look.
    /// New rectangle drags pass `0`.
    pub fn rectangle(width: f32, height: f32, corner_radius: f32) -> Self {
        let width = finite_extent(width);
        let height = finite_extent(height);
        let limit = width.min(height) * 0.5;
        let radius = if corner_radius.is_finite() {
            corner_radius.max(0.0).min(limit)
        } else {
            0.0
        };
        if radius <= 0.0 {
            return Self {
                closed: true,
                points: vec![
                    PathPoint::corner(Vec2::new(0.0, 0.0)),
                    PathPoint::corner(Vec2::new(width, 0.0)),
                    PathPoint::corner(Vec2::new(width, height)),
                    PathPoint::corner(Vec2::new(0.0, height)),
                ],
            };
        }
        let k = KAPPA * radius;
        let w = width;
        let h = height;
        let r = radius;
        Self {
            closed: true,
            points: vec![
                PathPoint {
                    anchor: Vec2::new(r, 0.0),
                    handle_in: Some(Vec2::new(-k, 0.0)),
                    handle_out: None,
                },
                PathPoint {
                    anchor: Vec2::new(w - r, 0.0),
                    handle_in: None,
                    handle_out: Some(Vec2::new(k, 0.0)),
                },
                PathPoint {
                    anchor: Vec2::new(w, r),
                    handle_in: Some(Vec2::new(0.0, -k)),
                    handle_out: None,
                },
                PathPoint {
                    anchor: Vec2::new(w, h - r),
                    handle_in: None,
                    handle_out: Some(Vec2::new(0.0, k)),
                },
                PathPoint {
                    anchor: Vec2::new(w - r, h),
                    handle_in: Some(Vec2::new(k, 0.0)),
                    handle_out: None,
                },
                PathPoint {
                    anchor: Vec2::new(r, h),
                    handle_in: None,
                    handle_out: Some(Vec2::new(-k, 0.0)),
                },
                PathPoint {
                    anchor: Vec2::new(0.0, h - r),
                    handle_in: Some(Vec2::new(0.0, k)),
                    handle_out: None,
                },
                PathPoint {
                    anchor: Vec2::new(0.0, r),
                    handle_in: None,
                    handle_out: Some(Vec2::new(0.0, -k)),
                },
            ],
        }
    }

    /// Inscribed ellipse. Four cubic anchors sit on the edge midpoints.
    pub fn ellipse(width: f32, height: f32) -> Self {
        let width = finite_extent(width);
        let height = finite_extent(height);
        let rx = width * 0.5;
        let ry = height * 0.5;
        let kx = KAPPA * rx;
        let ky = KAPPA * ry;
        Self {
            closed: true,
            points: vec![
                PathPoint {
                    anchor: Vec2::new(rx, 0.0),
                    handle_in: Some(Vec2::new(-kx, 0.0)),
                    handle_out: Some(Vec2::new(kx, 0.0)),
                },
                PathPoint {
                    anchor: Vec2::new(width, ry),
                    handle_in: Some(Vec2::new(0.0, -ky)),
                    handle_out: Some(Vec2::new(0.0, ky)),
                },
                PathPoint {
                    anchor: Vec2::new(rx, height),
                    handle_in: Some(Vec2::new(kx, 0.0)),
                    handle_out: Some(Vec2::new(-kx, 0.0)),
                },
                PathPoint {
                    anchor: Vec2::new(0.0, ry),
                    handle_in: Some(Vec2::new(0.0, ky)),
                    handle_out: Some(Vec2::new(0.0, -ky)),
                },
            ],
        }
    }

    /// Regular polygon stretched so its bounds are `width` by `height`.
    ///
    /// `sides` is clamped to `3..=64`. The result has no handles.
    pub fn polygon(sides: u32, width: f32, height: f32) -> Self {
        let sides = sides.clamp(3, 64);
        let width = finite_extent(width);
        let height = finite_extent(height);
        let mut raw = Vec::with_capacity(sides as usize);
        for index in 0..sides {
            let theta =
                -std::f32::consts::FRAC_PI_2 + index as f32 * std::f32::consts::TAU / sides as f32;
            raw.push(Vec2::new(theta.cos(), theta.sin()));
        }
        let min_x = raw
            .iter()
            .map(|point| point.x)
            .fold(f32::INFINITY, f32::min);
        let min_y = raw
            .iter()
            .map(|point| point.y)
            .fold(f32::INFINITY, f32::min);
        let max_x = raw
            .iter()
            .map(|point| point.x)
            .fold(f32::NEG_INFINITY, f32::max);
        let max_y = raw
            .iter()
            .map(|point| point.y)
            .fold(f32::NEG_INFINITY, f32::max);
        let span_x = (max_x - min_x).max(f32::EPSILON);
        let span_y = (max_y - min_y).max(f32::EPSILON);
        Self {
            closed: true,
            points: raw
                .into_iter()
                .map(|point| {
                    PathPoint::corner(Vec2::new(
                        (point.x - min_x) / span_x * width,
                        (point.y - min_y) / span_y * height,
                    ))
                })
                .collect(),
        }
    }

    /// Axis-aligned bounds of anchors and handle endpoints.
    pub fn bounds(&self) -> crate::math::Aabb {
        crate::math::Aabb::from_points(self.points.iter().flat_map(|point| point.samples()))
            .unwrap_or(crate::math::Aabb {
                min: Vec2::ZERO,
                max: Vec2::ZERO,
            })
    }

    /// Width and height of [`Self::bounds`].
    pub fn size(&self) -> Vec2 {
        let bounds = self.bounds();
        Vec2::new(bounds.width().max(0.0), bounds.height().max(0.0))
    }

    /// Shifts anchors so the bounds minimum is `(0, 0)`. Handle offsets are unchanged.
    ///
    /// Returns the local shift that was subtracted from each anchor.
    pub fn shift_to_origin(&mut self) -> Vec2 {
        let min = self.bounds().min;
        if !min.x.is_finite() || !min.y.is_finite() || (min.x == 0.0 && min.y == 0.0) {
            return Vec2::ZERO;
        }
        for point in &mut self.points {
            point.anchor.x -= min.x;
            point.anchor.y -= min.y;
        }
        min
    }

    /// Inserts one anchor that splits segment `index` at `t` and keeps the curve.
    pub fn split_segment(&mut self, index: usize, t: f32) -> bool {
        let count = self.points.len();
        let segments = if self.closed {
            count
        } else {
            count.saturating_sub(1)
        };
        if index >= segments || !(0.0..=1.0).contains(&t) {
            return false;
        }
        let next = (index + 1) % count;
        let start = self.points[index].anchor;
        let end = self.points[next].anchor;
        let control_out = self.points[index]
            .handle_out
            .map(|offset| Vec2::new(start.x + offset.x, start.y + offset.y))
            .unwrap_or(start);
        let control_in = self.points[next]
            .handle_in
            .map(|offset| Vec2::new(end.x + offset.x, end.y + offset.y))
            .unwrap_or(end);
        let (left_out, point, right_in) = split_cubic(start, control_out, control_in, end, t);
        self.points[index].handle_out = handle_offset(start, left_out);
        self.points[next].handle_in = handle_offset(end, right_in);
        self.points.insert(index + 1, point);
        true
    }
}

fn handle_offset(anchor: Vec2, tip: Vec2) -> Option<Vec2> {
    let offset = Vec2::new(tip.x - anchor.x, tip.y - anchor.y);
    if offset.x.hypot(offset.y) < 1e-3 {
        None
    } else {
        Some(offset)
    }
}

fn lerp(a: Vec2, b: Vec2, t: f32) -> Vec2 {
    Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// Splits one cubic at `t`. Returns the left control tip, the new anchor, and the right control tip.
fn split_cubic(p0: Vec2, c1: Vec2, c2: Vec2, p1: Vec2, t: f32) -> (Vec2, PathPoint, Vec2) {
    let a = lerp(p0, c1, t);
    let b = lerp(c1, c2, t);
    let c = lerp(c2, p1, t);
    let d = lerp(a, b, t);
    let e = lerp(b, c, t);
    let at = lerp(d, e, t);
    (
        a,
        PathPoint {
            anchor: at,
            handle_in: handle_offset(at, d),
            handle_out: handle_offset(at, e),
        },
        c,
    )
}

fn finite_extent(value: f32) -> f32 {
    if value.is_finite() { value.abs() } else { 0.0 }
}

/// Image placement data. Decoded pixels live in the asset store under `asset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Image {
    pub asset: AssetId,
    pub width: f32,
    pub height: f32,
}

/// Editable text box. `content` is shared so undo stores another `Arc`, not a copy of the string.
///
/// `width` and `height` are the local box before transform scale. Height grows
/// to fit hard line breaks and never shrinks on its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub content: Arc<str>,
    pub width: f32,
    pub height: f32,
    pub font_family: Option<Arc<str>>,
    pub font_size: f32,
    pub line_height: f32,
    pub color: Rgba,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub border_dashed: bool,
    pub border_dash_length: f32,
    pub border_dash_gap: f32,
    pub corner_radius: f32,
    pub padding: f32,
    /// 400 is regular, 500 is medium, 700 is bold.
    pub weight: f32,
    pub italic: bool,
    pub strikethrough: bool,
    pub align: TextAlign,
}

impl Text {
    pub const DEFAULT_WIDTH: f32 = 150.0;
    pub const DEFAULT_HEIGHT: f32 = 50.0;
    pub const DEFAULT_FONT_SIZE: f32 = 24.0;
    pub const DEFAULT_LINE_HEIGHT: f32 = 30.0;

    /// A box with the legacy default typography: medium weight, transparent chrome, 2px padding.
    pub fn new(content: impl AsRef<str>) -> Self {
        let mut text = Self {
            content: Arc::from(content.as_ref()),
            width: Self::DEFAULT_WIDTH,
            height: Self::DEFAULT_HEIGHT,
            font_family: None,
            font_size: Self::DEFAULT_FONT_SIZE,
            line_height: Self::DEFAULT_LINE_HEIGHT,
            color: Rgba::BLACK,
            fill: Rgba::TRANSPARENT,
            stroke: Rgba::TRANSPARENT,
            stroke_width: 0.0,
            border_dashed: false,
            border_dash_length: 6.0,
            border_dash_gap: 6.0,
            corner_radius: 0.0,
            padding: 2.0,
            weight: 500.0,
            italic: false,
            strikethrough: false,
            align: TextAlign::Left,
        };
        text.ensure_height_for_content();
        text
    }

    /// Height that fits `line_count` hard line breaks, padding included.
    pub fn height_for_lines(line_count: usize, line_height: f32, padding: f32) -> f32 {
        let line_count = line_count.max(1) as f32;
        let vertical_padding = padding.max(0.0) * 1.2;
        (line_count * line_height.max(0.0) + vertical_padding).max(8.0)
    }

    /// Grows `height` when hard `\n` lines no longer fit. A taller box stays tall.
    pub fn ensure_height_for_content(&mut self) {
        let line_count = if self.content.is_empty() {
            1
        } else {
            self.content.split('\n').count().max(1)
        };
        let needed = Self::height_for_lines(line_count, self.line_height, self.padding);
        if needed > self.height {
            self.height = needed;
        }
    }

    pub fn set_content(&mut self, content: impl AsRef<str>) {
        self.content = Arc::from(content.as_ref());
        self.ensure_height_for_content();
    }

    /// Keeps the current line-height ratio while changing the font size.
    pub fn set_font_size(&mut self, font_size: f32) {
        let ratio = if self.font_size > 0.0 {
            self.line_height / self.font_size
        } else {
            Self::DEFAULT_LINE_HEIGHT / Self::DEFAULT_FONT_SIZE
        };
        self.font_size = font_size.clamp(6.0, 1024.0);
        self.line_height = (self.font_size * ratio).clamp(1.0, 2048.0);
        self.ensure_height_for_content();
    }
}

/// Kind-specific data addressed by [`crate::PayloadId`].
#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    Path(VectorPath),
    Image(Image),
    Text(Text),
}

impl Payload {
    pub fn size(&self) -> Vec2 {
        match self {
            Payload::Path(path) => path.size(),
            Payload::Image(image) => Vec2::new(image.width, image.height),
            Payload::Text(text) => Vec2::new(text.width, text.height),
        }
    }

    pub fn asset_id(&self) -> Option<AssetId> {
        match self {
            Payload::Path(_) | Payload::Text(_) => None,
            Payload::Image(image) => Some(image.asset),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} != {b}");
    }

    #[test]
    fn sharp_rectangle_is_four_corners() {
        let path = VectorPath::rectangle(30.0, 20.0, 0.0);
        assert!(path.closed);
        assert_eq!(path.points.len(), 4);
        assert!(
            path.points
                .iter()
                .all(|point| point.handle_in.is_none() && point.handle_out.is_none())
        );
        let size = path.size();
        near(size.x, 30.0);
        near(size.y, 20.0);
        assert_eq!(path.points[0].anchor, Vec2::new(0.0, 0.0));
        assert_eq!(path.points[2].anchor, Vec2::new(30.0, 20.0));
    }

    #[test]
    fn rounded_rectangle_bakes_quarter_circles_inside_the_box() {
        let path = VectorPath::rectangle(40.0, 20.0, 100.0);
        assert!(path.closed);
        assert!(path.points.len() > 4);
        assert!(
            path.points
                .iter()
                .any(|point| point.handle_in.is_some() || point.handle_out.is_some())
        );
        let size = path.size();
        near(size.x, 40.0);
        near(size.y, 20.0);
        for point in path.points.iter().flat_map(|point| point.samples()) {
            assert!(point.x >= -1e-4 && point.x <= 40.0 + 1e-4);
            assert!(point.y >= -1e-4 && point.y <= 20.0 + 1e-4);
        }
    }

    #[test]
    fn ellipse_uses_four_cubic_midpoints() {
        let path = VectorPath::ellipse(20.0, 10.0);
        assert!(path.closed);
        assert_eq!(path.points.len(), 4);
        assert!(
            path.points
                .iter()
                .all(|point| point.handle_in.is_some() && point.handle_out.is_some())
        );
        let right = path
            .points
            .iter()
            .find(|point| (point.anchor.x - 20.0).abs() < 1e-4)
            .unwrap();
        near(right.anchor.y, 5.0);
        let size = path.size();
        near(size.x, 20.0);
        near(size.y, 10.0);
    }

    #[test]
    fn polygon_clamps_sides_and_fills_the_box() {
        let hex = VectorPath::polygon(6, 30.0, 18.0);
        assert!(hex.closed);
        assert_eq!(hex.points.len(), 6);
        assert!(hex.points.iter().all(|point| point.handle_in.is_none()));
        let size = hex.size();
        near(size.x, 30.0);
        near(size.y, 18.0);
        assert_eq!(VectorPath::polygon(1, 10.0, 10.0).points.len(), 3);
        assert_eq!(VectorPath::polygon(200, 10.0, 10.0).points.len(), 64);
    }

    #[test]
    fn size_includes_handle_endpoints_and_short_paths_are_rejected() {
        let path = VectorPath {
            closed: false,
            points: vec![
                PathPoint {
                    anchor: Vec2::new(2.0, 2.0),
                    handle_in: Some(Vec2::new(-5.0, 0.0)),
                    handle_out: None,
                },
                PathPoint::corner(Vec2::new(4.0, 3.0)),
            ],
        };
        let size = path.size();
        near(size.x, 7.0);
        near(size.y, 1.0);
        assert!(VectorPath::try_new(vec![PathPoint::corner(Vec2::ZERO)], false).is_none());
    }

    #[test]
    fn shift_to_origin_moves_anchors_and_keeps_handle_offsets() {
        let mut path = VectorPath::try_new(
            vec![
                PathPoint {
                    anchor: Vec2::new(3.0, 4.0),
                    handle_out: Some(Vec2::new(1.0, -2.0)),
                    handle_in: None,
                },
                PathPoint::corner(Vec2::new(8.0, 6.0)),
            ],
            false,
        )
        .unwrap();
        let shift = path.shift_to_origin();
        near(shift.x, 3.0);
        near(shift.y, 2.0);
        near(path.points[0].anchor.x, 0.0);
        near(path.points[0].anchor.y, 2.0);
        assert_eq!(path.points[0].handle_out, Some(Vec2::new(1.0, -2.0)));
        near(path.bounds().min.x, 0.0);
        near(path.bounds().min.y, 0.0);
    }

    #[test]
    fn splitting_a_line_keeps_both_halves_straight() {
        let mut path = VectorPath::try_new(
            vec![
                PathPoint::corner(Vec2::ZERO),
                PathPoint::corner(Vec2::new(10.0, 0.0)),
            ],
            false,
        )
        .unwrap();
        assert!(path.split_segment(0, 0.5));
        assert_eq!(path.points.len(), 3);
        near(path.points[1].anchor.x, 5.0);
        near(path.points[1].anchor.y, 0.0);
        for point in &path.points {
            near(point.anchor.y, 0.0);
            if let Some(offset) = point.handle_in {
                near(offset.y, 0.0);
            }
            if let Some(offset) = point.handle_out {
                near(offset.y, 0.0);
            }
        }
    }
}
