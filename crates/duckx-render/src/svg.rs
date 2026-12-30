//! SVG parsing, `resvg`-backed rasterization, SVG-to-vector conversion, and SVG export.

use std::fmt::Write as _;

use duckx_core::{
    FillRule, GradientSpread, GradientStop, LinearGradient, Paint, PathData, RadialGradient, Rgba,
    StrokeAlign, StrokeCap, StrokeJoin, Transform2D, Vec2, VectorPath,
};
use duckx_geom::{Affine, BezPath, Point};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

/// Maximum accepted SVG payload size (8 MiB).
pub const MAX_SVG_BYTES: usize = 8 * 1024 * 1024;

/// Parsed SVG document tree.
pub type SvgTree = usvg::Tree;

/// Parses raw SVG bytes into a [`usvg::Tree`].
pub fn parse_svg_tree(bytes: &[u8]) -> Result<usvg::Tree, String> {
    if bytes.is_empty() {
        return Err("SVG file is empty".to_string());
    }
    if bytes.len() > MAX_SVG_BYTES {
        return Err(format!(
            "SVG exceeds maximum size of {} MB",
            MAX_SVG_BYTES / (1024 * 1024)
        ));
    }
    let options = usvg::Options::default();
    usvg::Tree::from_data(bytes, &options).map_err(|err| format!("Invalid SVG: {err}"))
}

/// Returns the positive finite intrinsic `(width, height)` declared by `bytes`.
pub fn svg_intrinsic_size(bytes: &[u8]) -> Option<(f32, f32)> {
    let tree = parse_svg_tree(bytes).ok()?;
    let size = tree.size();
    let w = size.width();
    let h = size.height();
    if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
        Some((w, h))
    } else {
        None
    }
}

/// Rasterizes a parsed SVG tree into straight BGRA bytes sized to `(box_w, box_h)` and rotated
/// clockwise by `rotation_degrees`, clamped so no output dimension exceeds `max_edge`.
///
/// When `tint` is `Some([r, g, b, a])`, all rendered alpha is tinted to that color.
/// When `tint` is `None`, the SVG's embedded colors are preserved.
pub fn rasterize_svg_bgra(
    tree: &usvg::Tree,
    box_w: f32,
    box_h: f32,
    rotation_degrees: f32,
    tint: Option<[u8; 4]>,
    max_edge: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    if max_edge == 0 || !box_w.is_finite() || !box_h.is_finite() || box_w <= 0.0 || box_h <= 0.0 {
        return None;
    }
    let svg_size = tree.size();
    let vb_w = svg_size.width();
    let vb_h = svg_size.height();
    if !vb_w.is_finite() || !vb_h.is_finite() || vb_w <= 0.0 || vb_h <= 0.0 {
        return None;
    }

    let max_f = max_edge as f32;
    let long = box_w.max(box_h);
    let clamp_scale = if long > max_f { max_f / long } else { 1.0 };
    let rw_f = (box_w * clamp_scale).max(1.0);
    let rh_f = (box_h * clamp_scale).max(1.0);

    let rot = if rotation_degrees.is_finite() {
        rotation_degrees
    } else {
        0.0
    };

    let (out_w, out_h, transform) = if rot.abs() < 0.05 {
        let out_w = rw_f.round().clamp(1.0, max_f) as u32;
        let out_h = rh_f.round().clamp(1.0, max_f) as u32;
        let sx = out_w as f32 / vb_w;
        let sy = out_h as f32 / vb_h;
        (out_w, out_h, Transform::from_scale(sx, sy))
    } else {
        let (raw_sin, raw_cos) = rot.to_radians().sin_cos();
        let snap_trig = |v: f32| -> f32 {
            let a = v.abs();
            if a < 1e-6 {
                0.0
            } else if (a - 1.0).abs() < 1e-6 {
                1.0
            } else {
                a
            }
        };
        let abs_sin = snap_trig(raw_sin);
        let abs_cos = snap_trig(raw_cos);
        let raw_out_w = (rw_f * abs_cos + rh_f * abs_sin).ceil().max(1.0);
        let raw_out_h = (rw_f * abs_sin + rh_f * abs_cos).ceil().max(1.0);
        let out_long = raw_out_w.max(raw_out_h);
        let rot_fit = if out_long > max_f {
            max_f / out_long
        } else {
            1.0
        };
        let adj_rw = (rw_f * rot_fit).max(1.0);
        let adj_rh = (rh_f * rot_fit).max(1.0);
        let out_w = (raw_out_w * rot_fit).round().clamp(1.0, max_f) as u32;
        let out_h = (raw_out_h * rot_fit).round().clamp(1.0, max_f) as u32;
        let transform = Transform::from_scale(adj_rw / vb_w, adj_rh / vb_h)
            .post_translate(-adj_rw * 0.5, -adj_rh * 0.5)
            .post_rotate(rot)
            .post_translate(out_w as f32 * 0.5, out_h as f32 * 0.5);
        (out_w, out_h, transform)
    };

    let mut pixmap = Pixmap::new(out_w, out_h)?;
    resvg::render(tree, transform, &mut pixmap.as_mut());
    let mut bgra = premul_rgba_to_straight_bgra(pixmap.data(), tint);
    if tint.is_none() {
        crate::alpha::bleed_bgra_transparent_rgb(out_w, out_h, &mut bgra);
    }
    Some((out_w, out_h, bgra))
}

/// Rasterizes raw SVG bytes into an aspect-preserving `edge × edge` square thumbnail in straight BGRA.
pub fn rasterize_svg_thumbnail_bgra(
    bytes: &[u8],
    edge: u32,
    tint: Option<[u8; 4]>,
) -> Option<(u32, u32, Vec<u8>)> {
    if edge == 0 {
        return None;
    }
    let tree = parse_svg_tree(bytes).ok()?;
    let svg_size = tree.size();
    let vb_w = svg_size.width();
    let vb_h = svg_size.height();
    if !vb_w.is_finite() || !vb_h.is_finite() || vb_w <= 0.0 || vb_h <= 0.0 {
        return None;
    }

    let edge_f = edge as f32;
    let scale = (edge_f / vb_w).min(edge_f / vb_h);
    let draw_w = vb_w * scale;
    let draw_h = vb_h * scale;
    let offset_x = (edge_f - draw_w) * 0.5;
    let offset_y = (edge_f - draw_h) * 0.5;

    let mut pixmap = Pixmap::new(edge, edge)?;
    let transform = Transform::from_scale(scale, scale).post_translate(offset_x, offset_y);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let mut bgra = premul_rgba_to_straight_bgra(pixmap.data(), tint);
    if tint.is_none() {
        crate::alpha::bleed_bgra_transparent_rgb(edge, edge, &mut bgra);
    }
    Some((edge, edge, bgra))
}

fn premul_rgba_to_straight_bgra(premul: &[u8], tint: Option<[u8; 4]>) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(premul.len());
    match tint {
        Some([tr, tg, tb, ta]) => {
            let ta16 = ta as u16;
            for px in premul.chunks_exact(4) {
                let a = px[3];
                if a == 0 || ta == 0 {
                    bgra.extend_from_slice(&[tb, tg, tr, 0]);
                } else {
                    let out_a = ((a as u16 * ta16 + 127) / 255) as u8;
                    bgra.extend_from_slice(&[tb, tg, tr, out_a]);
                }
            }
        }
        None => {
            for px in premul.chunks_exact(4) {
                let [r, g, b, a] = [px[0], px[1], px[2], px[3]];
                if a == 0 {
                    bgra.extend_from_slice(&[0, 0, 0, 0]);
                } else if a == 255 {
                    bgra.extend_from_slice(&[b, g, r, 255]);
                } else {
                    let a16 = a as u16;
                    let half = a16 / 2;
                    let ur = (((r as u16 * 255) + half) / a16).min(255) as u8;
                    let ug = (((g as u16 * 255) + half) / a16).min(255) as u8;
                    let ub = (((b as u16 * 255) + half) / a16).min(255) as u8;
                    bgra.extend_from_slice(&[ub, ug, ur, a]);
                }
            }
        }
    }
    bgra
}

/// Result of converting an SVG asset into editable [`VectorPath`] items.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgVectorImport {
    pub items: Vec<(String, VectorPath, Transform2D)>,
    pub skipped: Vec<String>,
}

/// Converts raw SVG bytes into editable [`VectorPath`] items scaled to `(target_width, target_height)`
/// with local origin at `(0, 0)`.
pub fn svg_to_vector(
    bytes: &[u8],
    target_width: f32,
    target_height: f32,
    tint: Option<Rgba>,
) -> Result<SvgVectorImport, String> {
    let tree = parse_svg_tree(bytes)?;
    let vb = tree.size();
    let vb_w = f64::from(vb.width().max(1e-4));
    let vb_h = f64::from(vb.height().max(1e-4));
    let sx = f64::from(target_width.max(1e-4)) / vb_w;
    let sy = f64::from(target_height.max(1e-4)) / vb_h;
    svg_tree_to_vector(&tree, Affine::scale_non_uniform(sx, sy), tint)
}

/// Converts raw SVG bytes into world-space [`VectorPath`] items positioned by an object's
/// `(svg_width, svg_height)` box and `transform`.
pub fn svg_to_vector_in_world(
    bytes: &[u8],
    svg_width: f32,
    svg_height: f32,
    transform: Transform2D,
    tint: Option<Rgba>,
) -> Result<SvgVectorImport, String> {
    let tree = parse_svg_tree(bytes)?;
    let vb = tree.size();
    let vb_w = f64::from(vb.width().max(1e-4));
    let vb_h = f64::from(vb.height().max(1e-4));
    let sx = f64::from(svg_width.max(1e-4)) / vb_w;
    let sy = f64::from(svg_height.max(1e-4)) / vb_h;
    let world_affine =
        transform.to_affine(Vec2::new(svg_width, svg_height)) * Affine::scale_non_uniform(sx, sy);
    svg_tree_to_vector(&tree, world_affine, tint)
}

/// Converts raw SVG bytes into a single compound [`VectorPath`] in local space
/// with origin shifted to `(0, 0)`, preserving relative sub-path positions and
/// carrying the first path's fill/stroke styling.
pub fn svg_to_compound_vector_path(bytes: &[u8]) -> Result<VectorPath, String> {
    let (w, h) = svg_intrinsic_size(bytes).unwrap_or((240.0, 240.0));
    let imported = svg_to_vector(bytes, w, h, None)?;
    let mut geoms = Vec::with_capacity(imported.items.len());
    let mut carrier: Option<VectorPath> = None;
    for (_, mut item_path, transform) in imported.items {
        let tx = transform.translation.x;
        let ty = transform.translation.y;
        if tx != 0.0 || ty != 0.0 {
            item_path.geometry =
                item_path
                    .geometry
                    .transformed(Affine::translate((f64::from(tx), f64::from(ty))));
        }
        if carrier.is_none() {
            carrier = Some(item_path.clone());
        }
        geoms.push(item_path.geometry);
    }
    let rule = carrier
        .as_ref()
        .map(|p| p.fill_rule())
        .unwrap_or(FillRule::NonZero);
    let geometry =
        PathData::make_compound(geoms, rule).ok_or_else(|| "SVG path is empty".to_string())?;
    let mut path = carrier.unwrap_or_else(|| VectorPath::from_geometry(geometry.clone()));
    path.geometry = geometry;
    path.shift_to_origin();
    if !path.is_valid() {
        return Err("SVG path is empty".to_string());
    }
    Ok(path)
}

fn svg_tree_to_vector(
    tree: &usvg::Tree,
    world_affine: Affine,
    tint: Option<Rgba>,
) -> Result<SvgVectorImport, String> {
    let mut out = SvgVectorImport {
        items: Vec::new(),
        skipped: Vec::new(),
    };
    collect_usvg_group(tree.root(), 1.0, world_affine, tint, &mut out);
    if out.items.is_empty() {
        return Err("SVG contains no convertible vector paths".to_string());
    }
    Ok(out)
}

fn push_skip_unique(skipped: &mut Vec<String>, reason: &str) {
    if !skipped.iter().any(|existing| existing == reason) {
        skipped.push(reason.to_string());
    }
}

fn usvg_to_affine(t: usvg::Transform) -> Affine {
    Affine::new([
        f64::from(t.sx),
        f64::from(t.ky),
        f64::from(t.kx),
        f64::from(t.sy),
        f64::from(t.tx),
        f64::from(t.ty),
    ])
}

fn affine_avg_scale(a: Affine) -> f32 {
    let c = a.as_coeffs();
    let det = (c[0] * c[3] - c[1] * c[2]).abs();
    if det.is_finite() && det > 1e-8 {
        det.sqrt() as f32
    } else {
        1.0
    }
}

fn collect_usvg_group(
    group: &usvg::Group,
    inherited_opacity: f32,
    world_affine: Affine,
    tint: Option<Rgba>,
    out: &mut SvgVectorImport,
) {
    let group_opacity = (inherited_opacity * group.opacity().get()).clamp(0.0, 1.0);
    if group.clip_path().is_some() {
        push_skip_unique(
            &mut out.skipped,
            "clipPath is not supported in editable paths",
        );
    }
    if group.mask().is_some() {
        push_skip_unique(&mut out.skipped, "mask is not supported in editable paths");
    }
    if !group.filters().is_empty() {
        push_skip_unique(
            &mut out.skipped,
            "SVG filters are not supported in editable paths",
        );
    }

    for node in group.children() {
        match node {
            usvg::Node::Group(child_group) => {
                collect_usvg_group(child_group, group_opacity, world_affine, tint, out);
            }
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }
                if let Some(item) = convert_usvg_path(
                    path,
                    group_opacity,
                    world_affine,
                    tint,
                    out.items.len() + 1,
                    &mut out.skipped,
                ) {
                    out.items.push(item);
                }
            }
            usvg::Node::Image(_) => {
                push_skip_unique(&mut out.skipped, "embedded raster <image> skipped");
            }
            usvg::Node::Text(text) => {
                let flattened = text.flattened();
                if flattened.children().is_empty() {
                    push_skip_unique(&mut out.skipped, "<text> without glyph outlines skipped");
                } else {
                    collect_usvg_group(flattened, group_opacity, world_affine, tint, out);
                }
            }
        }
    }
}

pub(crate) fn paint_box_size(size: Vec2) -> (f64, f64) {
    let w = if size.x.is_finite() && size.x.abs() > 1e-4 {
        f64::from(size.x)
    } else {
        1.0
    };
    let h = if size.y.is_finite() && size.y.abs() > 1e-4 {
        f64::from(size.y)
    } else {
        1.0
    };
    (w, h)
}

pub(crate) fn opt_affine(t: Option<[f32; 6]>) -> Affine {
    match t {
        Some([sx, ky, kx, sy, tx, ty]) => Affine::new([
            f64::from(sx),
            f64::from(ky),
            f64::from(kx),
            f64::from(sy),
            f64::from(tx),
            f64::from(ty),
        ]),
        None => Affine::IDENTITY,
    }
}

pub(crate) fn affine_to_coeffs_opt(a: Affine) -> Option<[f32; 6]> {
    let c = a.as_coeffs();
    if !c.iter().all(|v| v.is_finite()) {
        return None;
    }
    const IDENTITY: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    if c.iter()
        .zip(IDENTITY.iter())
        .all(|(v, id)| (v - id).abs() <= 1e-5)
    {
        None
    } else {
        Some([
            c[0] as f32,
            c[1] as f32,
            c[2] as f32,
            c[3] as f32,
            c[4] as f32,
            c[5] as f32,
        ])
    }
}

pub(crate) fn affine_is_similarity(a: Affine) -> Option<f64> {
    let [sx, ky, kx, sy, _, _] = a.as_coeffs();
    let len_x = sx.hypot(ky);
    let len_y = kx.hypot(sy);
    if !len_x.is_finite() || !len_y.is_finite() || len_x < 1e-8 || len_y < 1e-8 {
        return None;
    }
    let dot = sx * kx + ky * sy;
    if (len_x - len_y).abs() <= 1e-4 * len_x.max(len_y) && dot.abs() <= 1e-4 * len_x * len_y {
        Some(0.5 * (len_x + len_y))
    } else {
        None
    }
}

fn affine_is_axis_aligned(a: Affine) -> bool {
    let [_, ky, kx, _, _, _] = a.as_coeffs();
    ky.abs() <= 1e-6 && kx.abs() <= 1e-6
}

fn convert_usvg_spread(spread: usvg::SpreadMethod) -> GradientSpread {
    match spread {
        usvg::SpreadMethod::Pad => GradientSpread::Pad,
        usvg::SpreadMethod::Reflect => GradientSpread::Reflect,
        usvg::SpreadMethod::Repeat => GradientSpread::Repeat,
    }
}

fn convert_usvg_stops(
    stops: &[usvg::Stop],
    opacity: f32,
    tint: Option<Rgba>,
) -> Vec<GradientStop> {
    stops
        .iter()
        .map(|s| {
            let base_a = (s.opacity().get() * opacity).clamp(0.0, 1.0);
            let color = match tint {
                Some(t) => Rgba::new(t.r, t.g, t.b, (t.a * base_a).clamp(0.0, 1.0)),
                None => {
                    let c = s.color();
                    Rgba::new(
                        f32::from(c.red) / 255.0,
                        f32::from(c.green) / 255.0,
                        f32::from(c.blue) / 255.0,
                        base_a,
                    )
                }
            };
            GradientStop::new(s.offset().get(), color)
        })
        .collect()
}

fn usvg_paint_to_core_paint(
    paint: &usvg::Paint,
    opacity: f32,
    path_local_to_norm: Affine,
    tint: Option<Rgba>,
    skipped: &mut Vec<String>,
) -> Paint {
    let op = opacity.clamp(0.0, 1.0);
    match paint {
        usvg::Paint::Color(c) => {
            let base = Rgba::new(
                f32::from(c.red) / 255.0,
                f32::from(c.green) / 255.0,
                f32::from(c.blue) / 255.0,
                1.0,
            );
            let effective = match tint {
                Some(t) => Rgba::new(t.r, t.g, t.b, (t.a * base.a * op).clamp(0.0, 1.0)),
                None => Rgba::new(base.r, base.g, base.b, (base.a * op).clamp(0.0, 1.0)),
            };
            Paint::Solid(effective)
        }
        usvg::Paint::LinearGradient(g) => {
            let stops = convert_usvg_stops(g.stops(), op, tint);
            if stops.is_empty() {
                return Paint::TRANSPARENT;
            }
            if stops.len() == 1 {
                return Paint::Solid(stops[0].color);
            }
            let m = path_local_to_norm * usvg_to_affine(g.transform());
            let c = m.as_coeffs();
            let det = c[0] * c[3] - c[1] * c[2];
            let dx = g.x2() - g.x1();
            let dy = g.y2() - g.y1();
            if !det.is_finite() || det.abs() < 1e-12 || dx.hypot(dy) < 1e-6 {
                return Paint::Solid(stops.last().map(|s| s.color).unwrap_or(Rgba::TRANSPARENT));
            }
            let spread = convert_usvg_spread(g.spread_method());
            let can_fold = affine_is_similarity(m).is_some()
                || (affine_is_axis_aligned(m) && (dx.abs() < 1e-6 || dy.abs() < 1e-6));
            let (start, end, transform) = if can_fold {
                let p1 = m * Point::new(f64::from(g.x1()), f64::from(g.y1()));
                let p2 = m * Point::new(f64::from(g.x2()), f64::from(g.y2()));
                (
                    Vec2::new(p1.x as f32, p1.y as f32),
                    Vec2::new(p2.x as f32, p2.y as f32),
                    None,
                )
            } else {
                (
                    Vec2::new(g.x1(), g.y1()),
                    Vec2::new(g.x2(), g.y2()),
                    affine_to_coeffs_opt(m),
                )
            };
            Paint::Linear(
                LinearGradient {
                    start,
                    end,
                    stops,
                    spread,
                    transform,
                }
                .sanitized(),
            )
        }
        usvg::Paint::RadialGradient(g) => {
            let stops = convert_usvg_stops(g.stops(), op, tint);
            if stops.is_empty() {
                return Paint::TRANSPARENT;
            }
            if stops.len() == 1 {
                return Paint::Solid(stops[0].color);
            }
            let m = path_local_to_norm * usvg_to_affine(g.transform());
            let c = m.as_coeffs();
            let det = c[0] * c[3] - c[1] * c[2];
            let r = g.r().get();
            if !det.is_finite() || det.abs() < 1e-12 || r <= 1e-6 {
                return Paint::Solid(stops.last().map(|s| s.color).unwrap_or(Rgba::TRANSPARENT));
            }
            let spread = convert_usvg_spread(g.spread_method());
            let (center, radius, focal, focal_radius, transform) =
                if let Some(scale) = affine_is_similarity(m) {
                    let cp = m * Point::new(f64::from(g.cx()), f64::from(g.cy()));
                    let fp = m * Point::new(f64::from(g.fx()), f64::from(g.fy()));
                    (
                        Vec2::new(cp.x as f32, cp.y as f32),
                        (f64::from(r) * scale) as f32,
                        Vec2::new(fp.x as f32, fp.y as f32),
                        (f64::from(g.fr().get()) * scale) as f32,
                        None,
                    )
                } else {
                    (
                        Vec2::new(g.cx(), g.cy()),
                        r,
                        Vec2::new(g.fx(), g.fy()),
                        g.fr().get(),
                        affine_to_coeffs_opt(m),
                    )
                };
            Paint::Radial(
                RadialGradient {
                    center,
                    radius,
                    focal,
                    focal_radius,
                    stops,
                    spread,
                    transform,
                }
                .sanitized(),
            )
        }
        usvg::Paint::Pattern(_) => {
            push_skip_unique(skipped, "SVG pattern paint approximated");
            let effective = match tint {
                Some(t) => Rgba::new(t.r, t.g, t.b, (t.a * op).clamp(0.0, 1.0)),
                None => Rgba::new(0.0, 0.0, 0.0, op),
            };
            Paint::Solid(effective)
        }
    }
}

fn convert_usvg_path(
    path: &usvg::Path,
    group_opacity: f32,
    world_affine: Affine,
    tint: Option<Rgba>,
    ordinal: usize,
    skipped: &mut Vec<String>,
) -> Option<(String, VectorPath, Transform2D)> {
    use resvg::tiny_skia::PathSegment as S;

    let full_affine = world_affine * usvg_to_affine(path.abs_transform());
    let pt = |p: resvg::tiny_skia::Point| Point::new(f64::from(p.x), f64::from(p.y));
    let mut bez = BezPath::new();
    for seg in path.data().segments() {
        match seg {
            S::MoveTo(p) => bez.move_to(pt(p)),
            S::LineTo(p) => bez.line_to(pt(p)),
            S::QuadTo(a, p) => bez.quad_to(pt(a), pt(p)),
            S::CubicTo(a, b, p) => bez.curve_to(pt(a), pt(b), pt(p)),
            S::Close => bez.close_path(),
        }
    }
    bez.apply_affine(full_affine);

    let fill_rule = match path.fill().map(|f| f.rule()) {
        Some(usvg::FillRule::EvenOdd) => FillRule::EvenOdd,
        Some(usvg::FillRule::NonZero) | None => FillRule::NonZero,
    };
    let geom = PathData::from_bezpath(&bez, fill_rule);
    if !geom.is_valid() {
        return None;
    }

    let mut vec_path = VectorPath::from_geometry(geom);
    // Shift to origin BEFORE converting gradients so normalized [0..1] box coordinates match.
    let shift = vec_path.shift_to_origin();
    let (pw, ph) = paint_box_size(vec_path.size());
    let path_local_to_norm = Affine::scale_non_uniform(1.0 / pw, 1.0 / ph)
        * Affine::translate((-f64::from(shift.x), -f64::from(shift.y)))
        * full_affine;

    vec_path.fill = Some(match path.fill() {
        Some(fill) => usvg_paint_to_core_paint(
            fill.paint(),
            (fill.opacity().get() * group_opacity).clamp(0.0, 1.0),
            path_local_to_norm,
            tint,
            skipped,
        ),
        None => Paint::TRANSPARENT,
    });

    if let Some(stroke) = path.stroke() {
        let scale = affine_avg_scale(full_affine);
        vec_path.stroke = usvg_paint_to_core_paint(
            stroke.paint(),
            (stroke.opacity().get() * group_opacity).clamp(0.0, 1.0),
            path_local_to_norm,
            tint,
            skipped,
        );
        vec_path.stroke_width = (stroke.width().get() * scale).max(0.0);
        vec_path.stroke_cap = match stroke.linecap() {
            usvg::LineCap::Butt => StrokeCap::Butt,
            usvg::LineCap::Round => StrokeCap::Round,
            usvg::LineCap::Square => StrokeCap::Square,
        };
        vec_path.stroke_join = match stroke.linejoin() {
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => StrokeJoin::Miter,
            usvg::LineJoin::Round => StrokeJoin::Round,
            usvg::LineJoin::Bevel => StrokeJoin::Bevel,
        };
        vec_path.stroke_miter_limit = stroke.miterlimit().get().max(1.0);
        if let Some(dash) = stroke.dasharray()
            && !dash.is_empty()
        {
            vec_path.border_dashed = true;
            vec_path.border_dash_length = (dash[0] * scale).max(0.5);
            vec_path.border_dash_gap = (dash.get(1).copied().unwrap_or(dash[0]) * scale).max(0.5);
        }
    }

    let name = if path.id().is_empty() {
        format!("SVG Path {ordinal}")
    } else {
        path.id().to_string()
    };
    Some((
        name,
        vec_path,
        Transform2D {
            translation: shift,
            ..Transform2D::IDENTITY
        },
    ))
}

/// Output of exporting document objects to SVG.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgExportOutput {
    pub svg: String,
    pub width: f32,
    pub height: f32,
}

/// Returns `true` if `payload` can participate in SVG export directly or as a container.
pub fn is_svg_exportable_payload(payload: &duckx_core::Payload) -> bool {
    matches!(
        payload,
        duckx_core::Payload::Path(_)
            | duckx_core::Payload::Svg(_)
            | duckx_core::Payload::Line(_)
            | duckx_core::Payload::Draw(_)
            | duckx_core::Payload::Group(_)
    )
}

/// Returns `true` if expanding `ids` produces at least one SVG-exportable leaf object
/// (`Path`, `Svg`, `Line`, or `Draw`).
pub fn can_export_objects_to_svg(
    document: &duckx_core::Document,
    ids: &[duckx_core::ObjectId],
) -> bool {
    let mut visited = std::collections::HashSet::new();
    for &id in ids {
        if object_has_svg_leaf(document, id, &mut visited) {
            return true;
        }
    }
    false
}

fn object_has_svg_leaf(
    document: &duckx_core::Document,
    id: duckx_core::ObjectId,
    visited: &mut std::collections::HashSet<duckx_core::ObjectId>,
) -> bool {
    let Some(payload) = document.object_payload_ref(id) else {
        return false;
    };
    match payload {
        duckx_core::Payload::Path(_)
        | duckx_core::Payload::Svg(_)
        | duckx_core::Payload::Line(_)
        | duckx_core::Payload::Draw(_) => true,
        duckx_core::Payload::Group(_) => {
            if !visited.insert(id) {
                return false;
            }
            duckx_core::group_members(document, id)
                .into_iter()
                .any(|m| object_has_svg_leaf(document, m, visited))
        }
        duckx_core::Payload::Frame(_) => {
            if !visited.insert(id) {
                return false;
            }
            duckx_core::frame_members(document, id)
                .into_iter()
                .any(|m| object_has_svg_leaf(document, m, visited))
        }
        _ => false,
    }
}

/// Exports selected document objects (or all root objects when `target_ids` is empty)
/// as a standalone SVG document.
///
/// Group members store world transforms directly on each member object in Duckx, so parent
/// group transforms are never composed when descending into groups.
pub fn export_document_objects_to_svg(
    document: &duckx_core::Document,
    target_ids: &[duckx_core::ObjectId],
    padding: f32,
    background: Option<Rgba>,
) -> Result<SvgExportOutput, String> {
    use std::collections::HashSet;

    let raw_ids: Vec<duckx_core::ObjectId> = if target_ids.is_empty() {
        document.stack_order()
    } else {
        target_ids.to_vec()
    };

    let mut expanded: Vec<duckx_core::ObjectId> = Vec::new();
    let mut seen = HashSet::new();
    for id in raw_ids {
        if seen.insert(id) {
            expanded.push(id);
        }
        if duckx_core::is_frame(document, id) {
            for member in duckx_core::frame_members(document, id) {
                if seen.insert(member) {
                    expanded.push(member);
                }
            }
        }
    }

    let candidate_set: HashSet<duckx_core::ObjectId> = expanded.iter().copied().collect();
    let mut entries: Vec<(i32, u32, u32, duckx_core::ObjectId)> = Vec::new();
    for id in expanded {
        if duckx_core::group_ancestors(document, id)
            .into_iter()
            .any(|ancestor| candidate_set.contains(&ancestor))
        {
            continue;
        }
        let Some(obj) = document.object(id) else {
            continue;
        };
        let Some(payload) = document.object_payload_ref(id) else {
            continue;
        };
        if !is_svg_exportable_payload(payload) {
            continue;
        }
        entries.push((obj.z_index(), id.index(), id.generation(), id));
    }
    entries.sort_by_key(|&(z, idx, generation, _)| (z, idx, generation));
    let resolved: Vec<duckx_core::ObjectId> = entries.into_iter().map(|(_, _, _, id)| id).collect();

    if resolved.is_empty() {
        return Err("No SVG-exportable vector objects found".to_string());
    }

    let pad = if padding.is_finite() {
        padding.max(0.0)
    } else {
        0.0
    };
    let has_bg = background.is_some_and(|c| c.a > 0.001);

    // Single raw SVG passthrough preserves gradients, clipPaths, filters, etc.
    if resolved.len() == 1
        && pad == 0.0
        && !has_bg
        && let Some(duckx_core::Payload::Svg(svg)) = document.object_payload_ref(resolved[0])
        && svg.preserve_colors
        && let Some(bytes) = document.asset_bytes(svg.asset)
        && let Some((w, h)) = svg_intrinsic_size(&bytes)
        && let Ok(raw_utf8) = std::str::from_utf8(&bytes)
    {
        return Ok(SvgExportOutput {
            svg: raw_utf8.to_string(),
            width: w,
            height: h,
        });
    }

    let mut nodes: Vec<SvgExportNode> = Vec::new();
    let mut visited = HashSet::new();
    for id in resolved {
        collect_svg_export_nodes(document, id, &mut visited, &mut nodes)?;
    }

    if nodes.is_empty() {
        return Err("No SVG-exportable vector objects found".to_string());
    }

    Ok(svg_export_nodes_to_svg(&nodes, pad, background))
}

enum SvgExportNode {
    Path(VectorPath, Transform2D),
    ClipGroup {
        mask: (VectorPath, Transform2D),
        children: Vec<SvgExportNode>,
    },
}

fn collect_svg_export_nodes(
    document: &duckx_core::Document,
    id: duckx_core::ObjectId,
    visited: &mut std::collections::HashSet<duckx_core::ObjectId>,
    out: &mut Vec<SvgExportNode>,
) -> Result<(), String> {
    let Some(obj) = document.object(id) else {
        return Ok(());
    };
    let transform = obj.transform();
    let Some(payload) = document.object_payload_ref(id) else {
        return Ok(());
    };
    match payload {
        duckx_core::Payload::Path(path) => {
            out.push(SvgExportNode::Path(path.clone(), transform));
        }
        duckx_core::Payload::Svg(svg) => {
            let Some(bytes) = document.asset_bytes(svg.asset) else {
                return Err("SVG asset data missing".to_string());
            };
            let tint = (!svg.preserve_colors).then_some(svg.color);
            let imported = svg_to_vector_in_world(&bytes, svg.width, svg.height, transform, tint)?;
            for (_, vp, xf) in imported.items {
                out.push(SvgExportNode::Path(vp, xf));
            }
        }
        duckx_core::Payload::Line(line) => {
            let mut tmp = Vec::new();
            push_line_as_svg_paths(line, transform, &mut tmp);
            for (vp, xf) in tmp {
                out.push(SvgExportNode::Path(vp, xf));
            }
        }
        duckx_core::Payload::Draw(draw) => {
            let mut tmp = Vec::new();
            push_draw_as_svg_paths(draw, transform, &mut tmp);
            for (vp, xf) in tmp {
                out.push(SvgExportNode::Path(vp, xf));
            }
        }
        duckx_core::Payload::Group(_) => {
            if !visited.insert(id) {
                return Ok(());
            }
            if duckx_core::is_clip_group(document, id) {
                let Some(mask_id) = duckx_core::clip_mask_id(document, id) else {
                    return Ok(());
                };
                let Some(mask_obj) = document.object(mask_id) else {
                    return Ok(());
                };
                let Some(duckx_core::Payload::Path(mask_path)) =
                    document.object_payload_ref(mask_id)
                else {
                    return Ok(());
                };
                let mut children = Vec::new();
                for member in duckx_core::clip_content_ids(document, id) {
                    collect_svg_export_nodes(document, member, visited, &mut children)?;
                }
                if !children.is_empty() {
                    out.push(SvgExportNode::ClipGroup {
                        mask: (mask_path.clone(), mask_obj.transform()),
                        children,
                    });
                }
                return Ok(());
            }
            for member in duckx_core::group_members(document, id) {
                collect_svg_export_nodes(document, member, visited, out)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn push_line_as_svg_paths(
    line: &duckx_core::Line,
    transform: Transform2D,
    out: &mut Vec<(VectorPath, Transform2D)>,
) {
    let affine = transform.to_affine(line.size());
    let p_from = affine * Point::new(f64::from(line.from.x), f64::from(line.from.y));
    let p_to = affine * Point::new(f64::from(line.to.x), f64::from(line.to.y));
    let from = Vec2::new(p_from.x as f32, p_from.y as f32);
    let to = Vec2::new(p_to.x as f32, p_to.y as f32);

    let mut path = VectorPath::from_parts(
        vec![
            duckx_core::PathPoint::corner(from),
            duckx_core::PathPoint::corner(to),
        ],
        false,
    );
    path.fill = Some(duckx_core::Paint::TRANSPARENT);
    path.stroke = duckx_core::Paint::Solid(line.stroke);
    path.stroke_width = line.stroke_width;
    path.stroke_cap = StrokeCap::Round;
    path.stroke_join = StrokeJoin::Round;
    path.border_dashed = line.stroke_dashed;
    path.border_dash_length = line.stroke_dash_length;
    path.border_dash_gap = line.stroke_dash_gap;
    out.push((path, Transform2D::IDENTITY));

    let push_arrow = |tip: Vec2, tail: Vec2, out: &mut Vec<(VectorPath, Transform2D)>| {
        let dx = tip.x - tail.x;
        let dy = tip.y - tail.y;
        let len = dx.hypot(dy);
        let half_len = line.stroke_width * line.arrow_size_ratio * 0.5;
        if len <= 0.01 || half_len <= 0.0 || line.stroke.a <= 0.001 {
            return;
        }
        let (ox, oy) = (dx / len, dy / len);
        let half_w = half_len * 2.0 / 3.0_f32.sqrt();
        let bx = tip.x - half_len * ox;
        let by = tip.y - half_len * oy;
        let mut arrow = VectorPath::from_parts(
            vec![
                duckx_core::PathPoint::corner(Vec2::new(
                    tip.x + half_len * ox,
                    tip.y + half_len * oy,
                )),
                duckx_core::PathPoint::corner(Vec2::new(bx - oy * half_w, by + ox * half_w)),
                duckx_core::PathPoint::corner(Vec2::new(bx + oy * half_w, by - ox * half_w)),
            ],
            true,
        );
        arrow.fill = Some(duckx_core::Paint::Solid(line.stroke));
        arrow.stroke = duckx_core::Paint::TRANSPARENT;
        arrow.stroke_width = 0.0;
        out.push((arrow, Transform2D::IDENTITY));
    };

    if line.arrow_start {
        push_arrow(from, to, out);
    }
    if line.arrow_end {
        push_arrow(to, from, out);
    }
}

fn push_draw_as_svg_paths(
    draw: &duckx_core::Draw,
    transform: Transform2D,
    out: &mut Vec<(VectorPath, Transform2D)>,
) {
    let affine = transform.to_affine(draw.size);
    for stroke in &draw.strokes {
        if stroke.points.len() < 2 {
            continue;
        }
        let pts: Vec<duckx_core::PathPoint> = stroke
            .points
            .iter()
            .map(|p| {
                let wp = affine * Point::new(f64::from(p.x), f64::from(p.y));
                duckx_core::PathPoint::corner(Vec2::new(wp.x as f32, wp.y as f32))
            })
            .collect();
        let mut path = VectorPath::from_parts(pts, false);
        path.fill = Some(duckx_core::Paint::TRANSPARENT);
        path.stroke = duckx_core::Paint::Solid(stroke.color);
        path.stroke_width = stroke.width;
        path.stroke_cap = StrokeCap::Round;
        path.stroke_join = StrokeJoin::Round;
        path.border_dashed = stroke.dashed;
        path.border_dash_length = stroke.dash_length;
        path.border_dash_gap = stroke.dash_gap;
        out.push((path, Transform2D::IDENTITY));
    }
}

/// Exports one or more `(VectorPath, Transform2D)` items as a standalone SVG document.
pub fn vector_paths_to_svg(items: &[(VectorPath, Transform2D)]) -> String {
    vector_paths_to_svg_output(items).svg
}

/// Exports one or more `(VectorPath, Transform2D)` items as an SVG document along with
/// the exact `viewBox` width and height so consumers avoid aspect-ratio distortion.
pub fn vector_paths_to_svg_output(items: &[(VectorPath, Transform2D)]) -> SvgExportOutput {
    vector_paths_to_svg_with_options(items, 0.0, None)
}

fn write_svg_stops(defs: &mut String, stops: &[GradientStop]) {
    for s in stops {
        let hex = rgba_hex(s.color);
        let _ = write!(
            defs,
            r#"      <stop offset="{:.4}" stop-color="{hex}""#,
            s.offset.clamp(0.0, 1.0)
        );
        if s.color.a < 0.999 {
            let _ = write!(defs, r#" stop-opacity="{:.4}""#, s.color.a.clamp(0.0, 1.0));
        }
        defs.push_str("/>\n");
    }
}

fn write_svg_spread(defs: &mut String, spread: GradientSpread) {
    match spread {
        GradientSpread::Pad => {}
        GradientSpread::Reflect => defs.push_str(r#" spreadMethod="reflect""#),
        GradientSpread::Repeat => defs.push_str(r#" spreadMethod="repeat""#),
    }
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn emit_procedural_svg_pattern(
    paint: &Paint,
    norm_to_svg: Affine,
    pattern_bounds: duckx_geom::Rect,
    defs: &mut String,
    next_grad_id: &mut usize,
) -> (String, Option<f32>) {
    if !paint.is_visible() {
        return ("none".to_string(), None);
    }
    let bx = pattern_bounds.x0;
    let by = pattern_bounds.y0;
    let bw = pattern_bounds.width().max(1.0);
    let bh = pattern_bounds.height().max(1.0);
    let max_dim = bw.max(bh);
    let scale = if max_dim > 512.0 {
        512.0 / max_dim
    } else if max_dim < 1.0 {
        1.0
    } else {
        1.0
    };
    let iw = (bw * scale).round().clamp(1.0, 512.0) as u32;
    let ih = (bh * scale).round().clamp(1.0, 512.0) as u32;

    let grad_to_svg =
        norm_to_svg * opt_affine(crate::rasterize::procedural_paint_transform(paint));
    let svg_to_grad = grad_to_svg.inverse();
    let mut rgba_buf = vec![0u8; (iw * ih * 4) as usize];
    for y in 0..ih {
        let sy = by + ((y as f64 + 0.5) / ih as f64) * bh;
        for x in 0..iw {
            let sx = bx + ((x as f64 + 0.5) / iw as f64) * bw;
            let gp = svg_to_grad * Point::new(sx, sy);
            let c = crate::rasterize::eval_procedural_paint(
                paint,
                Vec2::new(gp.x as f32, gp.y as f32),
            );
            let i = ((y * iw + x) * 4) as usize;
            rgba_buf[i] = (c.r.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba_buf[i + 1] = (c.g.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba_buf[i + 2] = (c.b.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba_buf[i + 3] = (c.a.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }

    let mut png_bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
    if image::ImageEncoder::write_image(
        encoder,
        &rgba_buf,
        iw,
        ih,
        image::ExtendedColorType::Rgba8,
    )
    .is_err()
    {
        return (rgba_hex(paint.representative_rgba()), None);
    }
    let b64 = encode_base64(&png_bytes);
    let id = format!("grad-{}", *next_grad_id);
    *next_grad_id += 1;
    let _ = write!(
        defs,
        r#"    <pattern id="{id}" patternUnits="userSpaceOnUse" x="{bx:.4}" y="{by:.4}" width="{bw:.4}" height="{bh:.4}">
      <image width="{bw:.4}" height="{bh:.4}" preserveAspectRatio="none" href="data:image/png;base64,{b64}"/>
    </pattern>
"#
    );
    (format!("url(#{id})"), None)
}

fn resolve_svg_paint(
    paint: &Paint,
    norm_to_svg: Affine,
    pattern_bounds: duckx_geom::Rect,
    defs: &mut String,
    next_grad_id: &mut usize,
) -> (String, Option<f32>) {
    match paint {
        Paint::Solid(c) => {
            if c.a > 0.001 {
                (rgba_hex(*c), Some(c.a))
            } else {
                ("none".to_string(), None)
            }
        }
        Paint::Linear(g) => {
            let g = g.sanitized();
            if !g.is_visible() {
                return ("none".to_string(), None);
            }
            let id = format!("grad-{}", *next_grad_id);
            *next_grad_id += 1;
            let full = norm_to_svg * opt_affine(g.transform);
            let dx = g.end.x - g.start.x;
            let dy = g.end.y - g.start.y;
            let can_fold = affine_is_similarity(full).is_some()
                || (affine_is_axis_aligned(full) && (dx.abs() < 1e-6 || dy.abs() < 1e-6));
            if can_fold {
                let p1 = full * Point::new(f64::from(g.start.x), f64::from(g.start.y));
                let p2 = full * Point::new(f64::from(g.end.x), f64::from(g.end.y));
                let _ = write!(
                    defs,
                    r#"    <linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{:.4}" y1="{:.4}" x2="{:.4}" y2="{:.4}""#,
                    p1.x, p1.y, p2.x, p2.y
                );
            } else {
                let c = full.as_coeffs();
                let _ = write!(
                    defs,
                    r#"    <linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{:.4}" y1="{:.4}" x2="{:.4}" y2="{:.4}" gradientTransform="matrix({:.6} {:.6} {:.6} {:.6} {:.6} {:.6})""#,
                    g.start.x, g.start.y, g.end.x, g.end.y, c[0], c[1], c[2], c[3], c[4], c[5]
                );
            }
            write_svg_spread(defs, g.spread);
            defs.push_str(">\n");
            write_svg_stops(defs, &g.stops);
            defs.push_str("    </linearGradient>\n");
            (format!("url(#{id})"), None)
        }
        Paint::Radial(g) => {
            let g = g.sanitized();
            if !g.is_visible() {
                return ("none".to_string(), None);
            }
            let id = format!("grad-{}", *next_grad_id);
            *next_grad_id += 1;
            let full = norm_to_svg * opt_affine(g.transform);
            if let Some(scale) = affine_is_similarity(full) {
                let cp = full * Point::new(f64::from(g.center.x), f64::from(g.center.y));
                let fp = full * Point::new(f64::from(g.focal.x), f64::from(g.focal.y));
                let r = (f64::from(g.radius) * scale).max(1e-4);
                let fr = (f64::from(g.focal_radius) * scale).max(0.0);
                let _ = write!(
                    defs,
                    r#"    <radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="{:.4}" cy="{:.4}" r="{:.4}""#,
                    cp.x, cp.y, r
                );
                if (fp.x - cp.x).abs() > 1e-4 || (fp.y - cp.y).abs() > 1e-4 {
                    let _ = write!(defs, r#" fx="{:.4}" fy="{:.4}""#, fp.x, fp.y);
                }
                if fr > 1e-4 {
                    let _ = write!(defs, r#" fr="{:.4}""#, fr);
                }
            } else {
                let c = full.as_coeffs();
                let r = g.radius.max(1e-4);
                let _ = write!(
                    defs,
                    r#"    <radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="{:.4}" cy="{:.4}" r="{:.4}" gradientTransform="matrix({:.6} {:.6} {:.6} {:.6} {:.6} {:.6})""#,
                    g.center.x, g.center.y, r, c[0], c[1], c[2], c[3], c[4], c[5]
                );
                if (g.focal.x - g.center.x).abs() > 1e-4
                    || (g.focal.y - g.center.y).abs() > 1e-4
                {
                    let _ = write!(defs, r#" fx="{:.4}" fy="{:.4}""#, g.focal.x, g.focal.y);
                }
                if g.focal_radius > 1e-4 {
                    let _ = write!(defs, r#" fr="{:.4}""#, g.focal_radius);
                }
            }
            write_svg_spread(defs, g.spread);
            defs.push_str(">\n");
            write_svg_stops(defs, &g.stops);
            defs.push_str("    </radialGradient>\n");
            (format!("url(#{id})"), None)
        }
        Paint::Conic(_) | Paint::Diamond(_) | Paint::Freeform(_) => {
            emit_procedural_svg_pattern(paint, norm_to_svg, pattern_bounds, defs, next_grad_id)
        }
    }
}

fn svg_export_nodes_bounds(nodes: &[SvgExportNode]) -> Option<duckx_geom::Rect> {
    let mut bounds: Option<duckx_geom::Rect> = None;
    for node in nodes {
        let nb = match node {
            SvgExportNode::Path(path, transform) => {
                let affine = transform.to_affine(path.size());
                let world = path.resolved_geometry(transform.scale).transformed(affine);
                let mut b = world.tight_bounds().or_else(|| world.control_bounds());
                if let Some(ref mut rect) = b
                    && path.stroke_align == StrokeAlign::Center
                    && path.stroke_width > 0.0
                    && path.stroke.is_visible()
                {
                    let inflate = f64::from(path.stroke_width * 0.5);
                    *rect = rect.inflate(inflate, inflate);
                }
                if path.stroke_align != StrokeAlign::Center
                    && path.stroke_width > 0.0
                    && path.stroke.is_visible()
                    && let Some(ws) = path
                        .resolved_stroke_geometry(transform.scale)
                        .map(|g| g.transformed(affine))
                    && let Some(sb) = ws.tight_bounds().or_else(|| ws.control_bounds())
                {
                    b = Some(match b {
                        Some(acc) => acc.union(sb),
                        None => sb,
                    });
                }
                b
            }
            SvgExportNode::ClipGroup {
                mask: (mask_path, mask_tf),
                children,
            } => {
                let mask_affine = mask_tf.to_affine(mask_path.size());
                let mask_world = mask_path
                    .resolved_geometry(mask_tf.scale)
                    .transformed(mask_affine);
                let mask_b = mask_world
                    .tight_bounds()
                    .or_else(|| mask_world.control_bounds());
                match (mask_b, svg_export_nodes_bounds(children)) {
                    (Some(m), Some(c)) => {
                        let inter = m.intersect(c);
                        if inter.width() > 0.0 && inter.height() > 0.0 {
                            Some(inter)
                        } else {
                            Some(m)
                        }
                    }
                    (Some(m), None) => Some(m),
                    (None, cb) => cb,
                }
            }
        };
        if let Some(b) = nb {
            bounds = Some(match bounds {
                Some(acc) => acc.union(b),
                None => b,
            });
        }
    }
    bounds
}

#[allow(clippy::too_many_arguments)]
fn write_svg_export_nodes(
    nodes: &[SvgExportNode],
    shift: Affine,
    w: f64,
    h: f64,
    defs: &mut String,
    body: &mut String,
    next_grad_id: &mut usize,
    next_clip_id: &mut usize,
    indent: &str,
) {
    for node in nodes {
        match node {
            SvgExportNode::ClipGroup {
                mask: (mask_path, mask_tf),
                children,
            } => {
                let mask_affine = mask_tf.to_affine(mask_path.size());
                let shifted_mask = mask_path
                    .resolved_geometry(mask_tf.scale)
                    .transformed(shift * mask_affine);
                let mask_d = shifted_mask.to_svg_d();
                if mask_d.is_empty() {
                    continue;
                }
                let clip_id = format!("clip-{}", *next_clip_id);
                *next_clip_id += 1;
                let clip_rule = match shifted_mask.fill_rule {
                    FillRule::EvenOdd => "evenodd",
                    FillRule::NonZero => "nonzero",
                };
                let _ = writeln!(
                    defs,
                    r#"    <clipPath id="{clip_id}"><path d="{mask_d}" clip-rule="{clip_rule}"/></clipPath>"#
                );
                let _ = writeln!(body, r#"{indent}<g clip-path="url(#{clip_id})">"#);
                let inner_indent = format!("{indent}  ");
                write_svg_export_nodes(
                    children,
                    shift,
                    w,
                    h,
                    defs,
                    body,
                    next_grad_id,
                    next_clip_id,
                    &inner_indent,
                );
                let _ = writeln!(body, "{indent}</g>");
            }
            SvgExportNode::Path(style, transform) => {
                let affine = transform.to_affine(style.size());
                let (pw, ph) = paint_box_size(style.size());
                let norm_to_svg = shift * affine * Affine::scale_non_uniform(pw, ph);
                let shifted = style
                    .resolved_geometry(transform.scale)
                    .transformed(shift * affine);
                let world_stroke = if style.stroke_align != StrokeAlign::Center
                    && style.stroke_width > 0.0
                    && style.stroke.is_visible()
                {
                    style
                        .resolved_stroke_geometry(transform.scale)
                        .map(|g| g.transformed(shift * affine))
                } else {
                    None
                };
                let d = shifted.to_svg_d();
                if d.is_empty() && world_stroke.is_none() {
                    continue;
                }
                let fill_bounds = shifted
                    .tight_bounds()
                    .or_else(|| shifted.control_bounds())
                    .unwrap_or_else(|| duckx_geom::Rect::new(0.0, 0.0, w, h));
                let fill_rule = match shifted.fill_rule {
                    FillRule::EvenOdd => "evenodd",
                    FillRule::NonZero => "nonzero",
                };
                let (fill_attr, fill_opacity) = match style.fill.as_ref() {
                    Some(paint) => resolve_svg_paint(
                        paint,
                        norm_to_svg,
                        fill_bounds,
                        defs,
                        next_grad_id,
                    ),
                    None => ("#4c8dff".to_string(), None),
                };

                if let Some(ws_shifted) = world_stroke {
                    if !d.is_empty() && fill_attr != "none" {
                        let _ = write!(
                            body,
                            r#"{indent}<path d="{d}" fill="{fill_attr}" fill-rule="{fill_rule}""#
                        );
                        if let Some(op) = fill_opacity
                            && op < 0.999
                        {
                            let _ = write!(body, r#" fill-opacity="{op:.4}""#);
                        }
                        body.push_str("/>\n");
                    }
                    let stroke_d = ws_shifted.to_svg_d();
                    if !stroke_d.is_empty() {
                        let stroke_bounds = ws_shifted
                            .tight_bounds()
                            .or_else(|| ws_shifted.control_bounds())
                            .unwrap_or(fill_bounds);
                        let (stroke_attr, stroke_opacity) = resolve_svg_paint(
                            &style.stroke,
                            norm_to_svg,
                            stroke_bounds,
                            defs,
                            next_grad_id,
                        );
                        if stroke_attr != "none" {
                            let stroke_fill_rule = match ws_shifted.fill_rule {
                                FillRule::EvenOdd => "evenodd",
                                FillRule::NonZero => "nonzero",
                            };
                            let _ = write!(
                                body,
                                r#"{indent}<path d="{stroke_d}" fill="{stroke_attr}" fill-rule="{stroke_fill_rule}""#
                            );
                            if let Some(op) = stroke_opacity
                                && op < 0.999
                            {
                                let _ = write!(body, r#" fill-opacity="{op:.4}""#);
                            }
                            body.push_str("/>\n");
                        }
                    }
                    continue;
                }

                let _ = write!(
                    body,
                    r#"{indent}<path d="{d}" fill="{fill_attr}" fill-rule="{fill_rule}""#
                );
                if let Some(op) = fill_opacity
                    && op < 0.999
                {
                    let _ = write!(body, r#" fill-opacity="{op:.4}""#);
                }
                if style.stroke_width > 0.0 && style.stroke.is_visible() {
                    let stroke_bounds = fill_bounds.inflate(
                        f64::from(style.stroke_width * 0.5),
                        f64::from(style.stroke_width * 0.5),
                    );
                    let (stroke_attr, stroke_opacity) = resolve_svg_paint(
                        &style.stroke,
                        norm_to_svg,
                        stroke_bounds,
                        defs,
                        next_grad_id,
                    );
                    if stroke_attr != "none" {
                        let cap = match style.stroke_cap {
                            StrokeCap::Butt => "butt",
                            StrokeCap::Round => "round",
                            StrokeCap::Square => "square",
                        };
                        let join = match style.stroke_join {
                            StrokeJoin::Miter => "miter",
                            StrokeJoin::Round => "round",
                            StrokeJoin::Bevel => "bevel",
                        };
                        let _ = write!(
                            body,
                            r#" stroke="{stroke_attr}" stroke-width="{:.4}" stroke-linecap="{cap}" stroke-linejoin="{join}""#,
                            style.stroke_width
                        );
                        if let Some(op) = stroke_opacity
                            && op < 0.999
                        {
                            let _ = write!(body, r#" stroke-opacity="{op:.4}""#);
                        }
                        if style.border_dashed {
                            let _ = write!(
                                body,
                                r#" stroke-dasharray="{:.4} {:.4}""#,
                                style.border_dash_length, style.border_dash_gap
                            );
                        }
                    }
                }
                body.push_str("/>\n");
            }
        }
    }
}

fn svg_export_nodes_to_svg(
    nodes: &[SvgExportNode],
    padding: f32,
    background: Option<Rgba>,
) -> SvgExportOutput {
    let bounds = svg_export_nodes_bounds(nodes);
    let pad = f64::from(if padding.is_finite() {
        padding.max(0.0)
    } else {
        0.0
    });
    let vb = bounds
        .unwrap_or_else(|| duckx_geom::Rect::new(0.0, 0.0, 100.0, 100.0))
        .inflate(pad, pad);
    let ox = vb.x0;
    let oy = vb.y0;
    let w = vb.width().max(1.0);
    let h = vb.height().max(1.0);
    let shift = Affine::translate((-ox, -oy));

    let mut defs = String::new();
    let mut next_grad_id: usize = 1;
    let mut next_clip_id: usize = 1;
    let mut body = String::new();

    if let Some(bg) = background
        && bg.a > 0.001
    {
        let bg_hex = rgba_hex(bg);
        if bg.a < 0.999 {
            let _ = writeln!(
                body,
                r#"  <rect width="100%" height="100%" fill="{bg_hex}" fill-opacity="{:.4}"/>"#,
                bg.a
            );
        } else {
            let _ = writeln!(
                body,
                r#"  <rect width="100%" height="100%" fill="{bg_hex}"/>"#
            );
        }
    }

    write_svg_export_nodes(
        nodes,
        shift,
        w,
        h,
        &mut defs,
        &mut body,
        &mut next_grad_id,
        &mut next_clip_id,
        "  ",
    );

    let mut svg = String::new();
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w:.4} {h:.4}" width="{w:.4}" height="{h:.4}">"#
    );
    if !defs.is_empty() {
        svg.push_str("  <defs>\n");
        svg.push_str(&defs);
        svg.push_str("  </defs>\n");
    }
    svg.push_str(&body);
    svg.push_str("</svg>\n");
    SvgExportOutput {
        svg,
        width: w as f32,
        height: h as f32,
    }
}

fn vector_paths_to_svg_with_options(
    items: &[(VectorPath, Transform2D)],
    padding: f32,
    background: Option<Rgba>,
) -> SvgExportOutput {
    let nodes: Vec<SvgExportNode> = items
        .iter()
        .map(|(p, tf)| SvgExportNode::Path(p.clone(), *tf))
        .collect();
    svg_export_nodes_to_svg(&nodes, padding, background)
}

/// Exports the document as SVG in paint order: frames, flow curves, other objects, then pointer pins.
pub fn document_scene_svg(document: &duckx_core::Document) -> String {
    use duckx_core::Payload;
    let mut ids = document.stack_order();
    ids.sort_by_key(|id| match document.object_payload_ref(*id) {
        Some(Payload::Frame(_)) => 0u8,
        Some(Payload::Flow(_)) => 2,
        _ => 1,
    });
    let mut pins = Vec::new();
    let mut body = String::new();
    let mut bounds: Option<duckx_core::Aabb> = None;
    let grow = |bounds: &mut Option<duckx_core::Aabb>, next: duckx_core::Aabb| {
        *bounds = Some(match *bounds {
            Some(prev) => duckx_core::Aabb {
                min: Vec2::new(prev.min.x.min(next.min.x), prev.min.y.min(next.min.y)),
                max: Vec2::new(prev.max.x.max(next.max.x), prev.max.y.max(next.max.y)),
            },
            None => next,
        });
    };
    for id in ids {
        let Some(payload) = document.object_payload_ref(id) else {
            continue;
        };
        if let Payload::Flow(flow) = payload {
            let Some(geometry) = document.resolve_flow(id) else {
                continue;
            };
            grow(&mut bounds, geometry.aabb());
            let [p0, p1, p2, p3] = geometry.control_points();
            let dash = if flow.stroke_dashed {
                format!(
                    r#" stroke-dasharray="{:.2} {:.2}""#,
                    flow.stroke_dash_length, flow.stroke_dash_gap
                )
            } else {
                String::new()
            };
            let _ = write!(
                body,
                r#"<path data-flow="curve" d="M {:.2} {:.2} C {:.2} {:.2} {:.2} {:.2} {:.2} {:.2}" fill="none" stroke="{}" stroke-width="{:.2}" stroke-linecap="round"{dash}/>\n"#,
                p0.x,
                p0.y,
                p1.x,
                p1.y,
                p2.x,
                p2.y,
                p3.x,
                p3.y,
                rgba_hex(flow.stroke),
                flow.stroke_width
            );
            for (visible, to, from) in [
                (flow.arrow_visible(duckx_core::FlowSide::Start), p0, p1),
                (flow.arrow_visible(duckx_core::FlowSide::End), p3, p2),
            ] {
                let (dx, dy) = (to.x - from.x, to.y - from.y);
                let len = dx.hypot(dy);
                let half_len = flow.stroke_width * flow.arrow_size_ratio * 0.5;
                if !visible || len <= 0.01 || half_len <= 0.0 {
                    continue;
                }
                let (ox, oy) = (dx / len, dy / len);
                let half_w = half_len * 2.0 / 3.0_f32.sqrt();
                let (bx, by) = (to.x - half_len * ox, to.y - half_len * oy);
                let _ = write!(
                    body,
                    r#"<polygon data-flow="arrow" points="{:.2},{:.2} {:.2},{:.2} {:.2},{:.2}" fill="{}"/>"#,
                    to.x + half_len * ox,
                    to.y + half_len * oy,
                    bx - oy * half_w,
                    by + ox * half_w,
                    bx + oy * half_w,
                    by - ox * half_w,
                    rgba_hex(flow.stroke)
                );
                body.push('\n');
            }
            if let Some(label) = flow.label.as_deref() {
                let mid = geometry.midpoint();
                let text = label
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let _ = write!(
                    body,
                    r##"<text data-flow="label" x="{:.2}" y="{:.2}" font-size="12" text-anchor="middle" dominant-baseline="middle" fill="#222222" stroke="#ffffff" stroke-width="3" paint-order="stroke">{}</text>"##,
                    mid.x, mid.y, text
                );
                body.push('\n');
            }
            for at in geometry.pins() {
                pins.push((at, flow.stroke));
            }
            continue;
        }
        let Some(aabb) = document.world_aabb(id) else {
            continue;
        };
        if aabb.width() <= 0.0 || aabb.height() <= 0.0 {
            continue;
        }
        grow(&mut bounds, aabb);
        let tag = if matches!(payload, Payload::Frame(_)) {
            "frame"
        } else {
            "object"
        };
        let _ = write!(
            body,
            "<rect data-flow=\"{tag}\" x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"none\" stroke=\"#888888\"/>\n",
            aabb.min.x,
            aabb.min.y,
            aabb.width(),
            aabb.height()
        );
    }
    for (at, color) in pins {
        let _ = write!(
            body,
            "<circle data-flow=\"pin\" cx=\"{:.2}\" cy=\"{:.2}\" r=\"6\" fill=\"#ffffff\" stroke=\"{}\"/>\n",
            at.x,
            at.y,
            rgba_hex(color)
        );
    }
    let bounds = bounds.unwrap_or(duckx_core::Aabb {
        min: Vec2::ZERO,
        max: Vec2::new(1.0, 1.0),
    });
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{:.2} {:.2} {:.2} {:.2}">\n{body}</svg>\n"#,
        bounds.min.x,
        bounds.min.y,
        bounds.width().max(1.0),
        bounds.height().max(1.0)
    )
}

fn rgba_hex(c: Rgba) -> String {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_scene_svg_paints_frames_then_flows_then_objects_then_pins() {
        use duckx_core::{
            Document, Flow, FlowAnchor, FlowEnd, FlowPointer, Group,
            ObjectId, Payload, Transform2D, Vec2,
        };
        let mut doc = Document::new();
        let frame = doc
            .add_frame(
                "Frame",
                duckx_core::Frame::new(400.0, 240.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let card = doc
            .add_group(
                "Card",
                Group::new(80.0, 40.0),
                Transform2D {
                    translation: Vec2::new(200.0, 40.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let flow = Flow::new(
            FlowEnd::Canvas(Vec2::new(20.0, 60.0)),
            FlowEnd::Object {
                target: card,
                anchor: FlowAnchor::Four(None),
                pointer: Some(FlowPointer::new(0.5, 0.5)),
            },
        );
        let flow_id = doc.add_flow("rel", flow).unwrap();
        let svg = document_scene_svg(&doc);
        let frame_at = svg.find("data-flow=\"frame\"").unwrap();
        let curve_at = svg.find("data-flow=\"curve\"").unwrap();
        let object_at = svg.find("data-flow=\"object\"").unwrap();
        let pin_at = svg.find("data-flow=\"pin\"").unwrap();
        assert!(
            frame_at < object_at && object_at < curve_at && curve_at < pin_at,
            "{svg}"
        );
        let _ = (frame, flow_id, ObjectId::from_parts, Payload::Group);
    }

    #[test]
    fn intrinsic_size_reads_viewbox_and_explicit_dimensions() {
        let vb_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 24"><rect width="48" height="24"/></svg>"#;
        assert_eq!(svg_intrinsic_size(vb_svg), Some((48.0, 24.0)));

        let wh_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><rect width="120" height="60"/></svg>"#;
        assert_eq!(svg_intrinsic_size(wh_svg), Some((120.0, 60.0)));

        assert!(svg_intrinsic_size(b"").is_none());
        assert!(svg_intrinsic_size(b"<not-svg").is_none());
    }

    #[test]
    fn rasterize_preserves_original_colors_when_tint_is_none() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4" fill="#ff2211"/></svg>"##;
        let tree = parse_svg_tree(svg).unwrap();
        let (w, h, bgra) = rasterize_svg_bgra(&tree, 16.0, 16.0, 0.0, None, 256).unwrap();
        assert_eq!((w, h), (16, 16));
        // Straight BGRA: [B=0x11, G=0x22, R=0xff, A=0xff]
        assert_eq!(&bgra[0..4], &[0x11, 0x22, 0xff, 0xff]);
    }

    #[test]
    fn rasterize_applies_tint_including_current_color_and_alpha() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8" fill="currentColor"><rect width="8" height="8"/></svg>"#;
        let tree = parse_svg_tree(svg).unwrap();
        let (w, h, bgra) =
            rasterize_svg_bgra(&tree, 16.0, 16.0, 0.0, Some([10, 80, 200, 128]), 256).unwrap();
        assert_eq!((w, h), (16, 16));
        assert_eq!(&bgra[0..4], &[200, 80, 10, 128]);
    }

    #[test]
    fn rasterize_rotation_expands_bounds_for_45_and_90_degrees() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><rect width="40" height="20" fill="#00ff00"/></svg>"##;
        let tree = parse_svg_tree(svg).unwrap();

        let (w45, h45, bgra45) = rasterize_svg_bgra(&tree, 40.0, 20.0, 45.0, None, 256).unwrap();
        assert!(w45 > 40 && h45 > 20);
        // Top-left corner of rotated box should be transparent, center should be green.
        assert_eq!(bgra45[3], 0);
        let center_idx = ((h45 as usize / 2) * w45 as usize + (w45 as usize / 2)) * 4;
        assert_eq!(&bgra45[center_idx..center_idx + 4], &[0, 255, 0, 255]);

        let (w90, h90, _) = rasterize_svg_bgra(&tree, 40.0, 20.0, 90.0, None, 256).unwrap();
        assert_eq!((w90, h90), (20, 40));
    }

    #[test]
    fn thumbnail_fits_non_square_svg_inside_square_with_transparent_margins() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 16"><rect width="64" height="16" fill="#0088ff"/></svg>"##;
        let (w, h, bgra) = rasterize_svg_thumbnail_bgra(svg, 64, None).unwrap();
        assert_eq!((w, h), (64, 64));
        // Top row should be transparent margin, middle row should be colored.
        assert_eq!(bgra[3], 0);
        let mid_idx = (32 * 64 + 32) * 4;
        assert_eq!(&bgra[mid_idx..mid_idx + 4], &[0xff, 0x88, 0x00, 0xff]);
    }

    #[test]
    fn svg_to_vector_preserves_evenodd_holes_transforms_arcs_and_quads() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <path id="donut" fill="#ff0000" fill-rule="evenodd" d="M 10 10 H 90 V 90 H 10 Z M 30 30 H 70 V 70 H 30 Z"/>
            <g transform="translate(10, 20) scale(2)">
                <rect x="0" y="0" width="10" height="5" fill="#00ff00"/>
                <circle cx="15" cy="10" r="5" stroke="#0000ff" stroke-width="2" fill="none"/>
            </g>
            <path d="M 0 0 Q 25 50 50 0 A 10 10 0 0 1 70 0" stroke="#111111" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
        </svg>"##;

        let imported = svg_to_vector(svg, 200.0, 200.0, None).unwrap();
        assert_eq!(imported.items.len(), 4);
        assert!(imported.skipped.is_empty());

        let (donut_name, donut, donut_xf) = &imported.items[0];
        assert_eq!(donut_name, "donut");
        assert_eq!(donut.contour_count(), 2);
        assert_eq!(donut.fill_rule(), FillRule::EvenOdd);
        assert!((donut_xf.translation.x - 20.0).abs() < 1e-3);
        assert!((donut.size().x - 160.0).abs() < 1e-3);

        let (_, circle, _) = &imported.items[2];
        assert_eq!(circle.fill, Some(duckx_core::Paint::TRANSPARENT));
        assert!((circle.stroke_width - 8.0).abs() < 1e-2);

        let (_, quad_arc, _) = &imported.items[3];
        assert_eq!(quad_arc.stroke_cap, StrokeCap::Round);
        assert_eq!(quad_arc.stroke_join, StrokeJoin::Round);

        // Round-trip export -> import
        let pairs: Vec<(VectorPath, Transform2D)> = imported
            .items
            .iter()
            .map(|(_, p, t)| (p.clone(), *t))
            .collect();
        let exported = vector_paths_to_svg(&pairs);
        let reimported = svg_to_vector(exported.as_bytes(), 200.0, 200.0, None).unwrap();
        assert_eq!(reimported.items.len(), 4);
        assert_eq!(reimported.items[0].1.contour_count(), 2);
        assert_eq!(reimported.items[0].1.fill_rule(), FillRule::EvenOdd);
    }

    #[test]
    fn svg_to_vector_reports_unsupported_features_without_failing() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
            <defs>
                <linearGradient id="g"><stop offset="0" stop-color="#123456"/><stop offset="1" stop-color="#abcdef"/></linearGradient>
                <clipPath id="c"><rect width="20" height="20"/></clipPath>
            </defs>
            <g clip-path="url(#c)">
                <rect width="40" height="40" fill="url(#g)"/>
            </g>
        </svg>"##;

        let imported = svg_to_vector(svg, 40.0, 40.0, None).unwrap();
        assert_eq!(imported.items.len(), 1);
        assert!(imported.skipped.iter().any(|s| s.contains("clipPath")));
        assert!(
            !imported
                .skipped
                .iter()
                .any(|s| s.contains("linearGradient"))
        );
        assert!(matches!(imported.items[0].1.fill, Some(Paint::Linear(_))));
    }

    #[test]
    fn svg_gradients_import_export_round_trip_and_match_resvg_pixels() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 80">
            <defs>
                <linearGradient id="lin" x1="0%" y1="0%" x2="100%" y2="100%">
                    <stop offset="0%" stop-color="#ff0000"/>
                    <stop offset="50%" stop-color="#00ff00"/>
                    <stop offset="100%" stop-color="#0000ff"/>
                </linearGradient>
                <radialGradient id="rad" cx="50%" cy="50%" r="50%" fx="30%" fy="30%" spreadMethod="reflect">
                    <stop offset="0%" stop-color="#ffff00"/>
                    <stop offset="100%" stop-color="#0044ff"/>
                </radialGradient>
                <linearGradient id="stk" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="120" y2="80">
                    <stop offset="0%" stop-color="#ff00ff"/>
                    <stop offset="100%" stop-color="#00ffff"/>
                </linearGradient>
            </defs>
            <rect x="0" y="0" width="60" height="80" fill="url(#lin)" stroke="url(#stk)" stroke-width="6"/>
            <ellipse cx="90" cy="40" rx="28" ry="36" fill="url(#rad)"/>
        </svg>"##;

        let imported = svg_to_vector(svg, 120.0, 80.0, None).unwrap();
        assert!(imported.skipped.is_empty(), "skipped={:?}", imported.skipped);
        assert_eq!(imported.items.len(), 2);
        assert!(matches!(imported.items[0].1.fill, Some(Paint::Linear(_))));
        assert!(matches!(imported.items[0].1.stroke, Paint::Linear(_)));
        let Some(Paint::Radial(ref rad)) = imported.items[1].1.fill else {
            panic!("expected radial gradient fill on ellipse");
        };
        assert_eq!(rad.spread, GradientSpread::Reflect);

        // Export -> check <defs> + gradients -> re-import
        let pairs: Vec<(VectorPath, Transform2D)> = imported
            .items
            .iter()
            .map(|(_, p, t)| (p.clone(), *t))
            .collect();
        let exported = vector_paths_to_svg(&pairs);
        assert!(exported.contains("<defs>"));
        assert!(exported.contains("<linearGradient"));
        assert!(exported.contains("<radialGradient"));
        assert!(exported.contains("spreadMethod=\"reflect\""));
        let reimported = svg_to_vector(exported.as_bytes(), 120.0, 80.0, None).unwrap();
        assert_eq!(reimported.items.len(), 2);
        assert!(matches!(reimported.items[0].1.fill, Some(Paint::Linear(_))));
        assert!(matches!(reimported.items[1].1.fill, Some(Paint::Radial(_))));

        // Pixel parity: resvg direct raster vs svg_to_vector -> rasterize_items_exact
        let tree = parse_svg_tree(svg).unwrap();
        let (rw, rh, resvg_bgra) = rasterize_svg_bgra(&tree, 120.0, 80.0, 0.0, None, 256).unwrap();
        assert_eq!((rw, rh), (120, 80));

        let items: Vec<crate::rasterize::RasterItem> = imported
            .items
            .into_iter()
            .map(|(_, path, transform)| crate::rasterize::RasterItem {
                transform,
                kind: crate::rasterize::RasterItemKind::Path {
                    path,
                    fallback_fill: Rgba::BLACK,
                },
            })
            .collect();
        let path_img = crate::rasterize::rasterize_items_exact(
            &items,
            duckx_core::Aabb {
                min: Vec2::ZERO,
                max: Vec2::new(120.0, 80.0),
            },
            120,
            80,
            &[],
        )
        .unwrap();

        for (x, y) in [(12, 12), (30, 40), (48, 66), (82, 30), (90, 40), (105, 55)] {
            let i = (y * 120 + x) * 4;
            let [rb, rg, rr, ra] = [
                resvg_bgra[i],
                resvg_bgra[i + 1],
                resvg_bgra[i + 2],
                resvg_bgra[i + 3],
            ];
            let p = [
                path_img.rgba[i],
                path_img.rgba[i + 1],
                path_img.rgba[i + 2],
                path_img.rgba[i + 3],
            ];
            let dr = (rr as i32 - p[0] as i32).abs();
            let dg = (rg as i32 - p[1] as i32).abs();
            let db = (rb as i32 - p[2] as i32).abs();
            let da = (ra as i32 - p[3] as i32).abs();
            assert!(
                dr <= 5 && dg <= 5 && db <= 5 && da <= 5,
                "pixel ({x},{y}) mismatch: resvg=[{rr},{rg},{rb},{ra}] path={p:?}"
            );
        }
    }

    #[test]
    fn svg_degenerate_gradients_fall_back_to_solid() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
            <defs>
                <linearGradient id="zero" x1="0.5" y1="0.5" x2="0.5" y2="0.5">
                    <stop offset="0" stop-color="#ff0000"/>
                    <stop offset="1" stop-color="#0000ff"/>
                </linearGradient>
                <linearGradient id="one">
                    <stop offset="0.5" stop-color="#00ff00"/>
                </linearGradient>
            </defs>
            <rect x="0" y="0" width="20" height="40" fill="url(#zero)"/>
            <rect x="20" y="0" width="20" height="40" fill="url(#one)"/>
        </svg>"##;

        let imported = svg_to_vector(svg, 40.0, 40.0, None).unwrap();
        assert_eq!(imported.items.len(), 2);
        assert!(matches!(imported.items[0].1.fill, Some(Paint::Solid(_))));
        assert!(matches!(imported.items[1].1.fill, Some(Paint::Solid(_))));
    }

    #[test]
    fn tinted_svg_transparent_pixels_carry_tint_rgb_and_untinted_bleeds_border() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect x="2" y="2" width="4" height="4" fill="#ffdc00"/></svg>"##;
        let tree = parse_svg_tree(svg).unwrap();

        let (w, h, tinted) =
            rasterize_svg_bgra(&tree, 16.0, 16.0, 0.0, Some([10, 80, 200, 255]), 256).unwrap();
        assert_eq!((w, h), (16, 16));
        // Transparent margin carries tint BGR with alpha=0.
        assert_eq!(&tinted[0..4], &[200, 80, 10, 0]);

        let (_, _, untinted) = rasterize_svg_bgra(&tree, 16.0, 16.0, 0.0, None, 256).unwrap();
        // Pixel adjacent to the yellow rect (x=3, y=4) is transparent (A=0) with bled yellow BGR.
        let adj_idx = (4 * 16 + 3) * 4;
        assert_eq!(untinted[adj_idx + 3], 0);
        assert!(untinted[adj_idx + 2] >= 250 && untinted[adj_idx + 1] >= 215);
    }

    #[test]
    fn vector_paths_to_svg_exports_inner_and_outer_strokes_as_outlined_paths() {
        let mut inner_rect = VectorPath::rectangle(100.0, 40.0, 0.0);
        inner_rect.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.0, 0.5, 1.0, 1.0)));
        inner_rect.stroke = duckx_core::Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0));
        inner_rect.stroke_width = 6.0;
        inner_rect.stroke_align = StrokeAlign::Inner;

        let inner_svg = vector_paths_to_svg(&[(inner_rect, Transform2D::IDENTITY)]);
        assert!(inner_svg.contains(r#"viewBox="0 0 100.0000 40.0000""#));
        assert!(inner_svg.contains(r##"fill="#ff0000""##));
        assert!(!inner_svg.contains("stroke="));

        let mut outer_rect = VectorPath::rectangle(100.0, 40.0, 0.0);
        outer_rect.fill = Some(duckx_core::Paint::TRANSPARENT);
        outer_rect.stroke = duckx_core::Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0));
        outer_rect.stroke_width = 8.0;
        outer_rect.stroke_align = StrokeAlign::Outer;

        let outer_svg = vector_paths_to_svg(&[(outer_rect, Transform2D::IDENTITY)]);
        assert!(outer_svg.contains(r#"viewBox="0 0 116.0000 56.0000""#));
        assert!(outer_svg.contains(r##"fill="#ff0000""##));
        assert!(!outer_svg.contains("stroke="));
    }

    #[test]
    fn export_document_objects_to_svg_handles_paths_groups_lines_draw_and_svg_passthrough() {
        use duckx_core::{Document, Draw, DrawStroke, Group, Line, Transform2D, Vec2};

        let mut doc = Document::new();
        let path = VectorPath::rectangle(40.0, 20.0, 0.0);
        let p1 = doc
            .add_path(
                "Rect",
                path,
                Transform2D {
                    translation: Vec2::new(10.0, 10.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        assert!(can_export_objects_to_svg(&doc, &[p1]));
        let single_out =
            export_document_objects_to_svg(&doc, &[p1], 4.0, Some(Rgba::new(1.0, 1.0, 1.0, 1.0)))
                .expect("single path export");
        assert!((single_out.width - 48.0).abs() < 1e-2);
        assert!((single_out.height - 28.0).abs() < 1e-2);
        assert!(single_out.svg.contains(r##"fill="#ffffff""##));

        // Raw SVG passthrough when single SVG with preserve_colors, no padding, no bg
        let raw_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/></linearGradient></defs><circle cx="12" cy="12" r="10" fill="url(#g)"/></svg>"##;
        let svg_id = doc
            .add_svg(
                "Grad",
                24.0,
                24.0,
                Rgba::BLACK,
                true,
                raw_svg,
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let pass = export_document_objects_to_svg(&doc, &[svg_id], 0.0, None)
            .expect("raw svg passthrough");
        assert!(pass.svg.contains("linearGradient"));
        assert_eq!((pass.width, pass.height), (24.0, 24.0));

        // Group with nested path (member stores world transform directly)
        let grp_id = doc
            .add_group(
                "Grp",
                Group::new(100.0, 100.0),
                Transform2D {
                    translation: Vec2::new(50.0, 50.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let mut child_path = VectorPath::rectangle(30.0, 30.0, 0.0);
        child_path.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.0, 1.0, 0.0, 1.0)));
        let _child = doc
            .add_path(
                "Child",
                child_path,
                Transform2D {
                    translation: Vec2::new(60.0, 60.0),
                    ..Transform2D::IDENTITY
                },
                Some(grp_id),
            )
            .unwrap();
        let grp_out = export_document_objects_to_svg(&doc, &[grp_id], 0.0, None)
            .expect("group export");
        assert!(grp_out.svg.contains(r##"fill="#00ff00""##));
        assert!((grp_out.width - 30.0).abs() < 1e-2);

        // Line with arrow and Draw stroke
        let (mut line, line_origin) = Line::from_endpoints(
            Vec2::new(0.0, 0.0),
            Vec2::new(80.0, 0.0),
            Rgba::new(0.0, 0.0, 1.0, 1.0),
            2.0,
        );
        line.arrow_end = true;
        let line_id = doc
            .add_line(
                "Line",
                line,
                Transform2D {
                    translation: line_origin,
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();

        let (draw, draw_origin) = Draw::from_stroke(DrawStroke {
            points: vec![Vec2::new(0.0, 20.0), Vec2::new(40.0, 40.0), Vec2::new(80.0, 25.0)],
            color: Rgba::new(1.0, 0.0, 0.0, 1.0),
            width: 3.0,
            dashed: false,
            dash_length: 6.0,
            dash_gap: 6.0,
        })
        .unwrap();
        let draw_id = doc
            .add_draw(
                "Draw",
                draw,
                Transform2D {
                    translation: draw_origin,
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();

        let mixed = export_document_objects_to_svg(&doc, &[line_id, draw_id], 0.0, None)
            .expect("line + draw export");
        assert!(mixed.svg.contains(r##"stroke="#0000ff""##));
        assert!(mixed.svg.contains(r##"fill="#0000ff""##));
        assert!(mixed.svg.contains(r##"stroke="#ff0000""##));

        // Empty / non-exportable selection returns Err
        let text_id = doc
            .add_text("Label", duckx_core::Text::new("hello"), Transform2D::IDENTITY, None)
            .unwrap();
        assert!(!can_export_objects_to_svg(&doc, &[text_id]));
        assert!(export_document_objects_to_svg(&doc, &[text_id], 0.0, None).is_err());
    }

    #[test]
    fn procedural_gradients_export_as_svg_pattern_and_render_via_resvg() {
        let red = Rgba::new(1.0, 0.0, 0.0, 1.0);
        let green = Rgba::new(0.0, 1.0, 0.0, 1.0);
        let blue = Rgba::new(0.0, 0.0, 1.0, 1.0);

        let mut p_conic = VectorPath::rectangle(60.0, 60.0, 0.0);
        p_conic.fill = Some(Paint::Conic(duckx_core::ConicGradient::centered(
            0.0,
            vec![
                GradientStop::new(0.0, red),
                GradientStop::new(0.5, blue),
                GradientStop::new(1.0, red),
            ],
        )));
        let mut p_diamond = VectorPath::rectangle(60.0, 60.0, 0.0);
        p_diamond.fill = Some(Paint::Diamond(duckx_core::DiamondGradient::centered(vec![
            GradientStop::new(0.0, green),
            GradientStop::new(1.0, blue),
        ])));
        let mut p_free = VectorPath::rectangle(60.0, 60.0, 0.0);
        p_free.fill = Some(Paint::Freeform(duckx_core::FreeformGradient::new(vec![
            duckx_core::FreeformPoint::new(Vec2::new(0.15, 0.5), red),
            duckx_core::FreeformPoint::new(Vec2::new(0.85, 0.5), blue),
        ])));

        let svg = vector_paths_to_svg(&[
            (p_conic, Transform2D::IDENTITY),
            (
                p_diamond,
                Transform2D {
                    translation: Vec2::new(70.0, 0.0),
                    ..Transform2D::IDENTITY
                },
            ),
            (
                p_free,
                Transform2D {
                    translation: Vec2::new(140.0, 0.0),
                    ..Transform2D::IDENTITY
                },
            ),
        ]);
        assert!(svg.contains("<pattern "), "{svg}");
        assert!(svg.contains("data:image/png;base64,"), "{svg}");

        let tree = parse_svg_tree(svg.as_bytes()).expect("resvg parses exported pattern SVG");
        let (rw, rh, bgra) = rasterize_svg_bgra(&tree, 200.0, 60.0, 0.0, None, 256).unwrap();
        assert_eq!((rw, rh), (200, 60));
        // Diamond center at x=100, y=30 should be green.
        let d_center = (30 * 200 + 100) * 4;
        assert!(
            bgra[d_center + 1] > 200 && bgra[d_center + 2] < 40,
            "diamond center via resvg: {:?}",
            &bgra[d_center..d_center + 4]
        );
        // Freeform left/right should be red / blue.
        let f_left = (30 * 200 + 149) * 4;
        let f_right = (30 * 200 + 191) * 4;
        assert!(bgra[f_left + 2] > 200, "freeform left via resvg");
        assert!(bgra[f_right] > 200, "freeform right via resvg");
    }

    #[test]
    fn export_document_objects_to_svg_emits_clip_path_for_clip_group() {
        use duckx_core::{AddObject, MakeClippingMask, NewObject, OpResult, Session};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut big = VectorPath::rectangle(120.0, 120.0, 0.0);
        big.fill = Some(Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)));
        big.stroke_width = 0.0;
        let OpResult::Done(content) = session.exec(AddObject {
            name: "BigRed".into(),
            object: NewObject::Path(big),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add content");
        };
        let mut mask_shape = VectorPath::ellipse(80.0, 80.0);
        mask_shape.fill = Some(Paint::Solid(Rgba::new(0.0, 1.0, 0.0, 1.0)));
        mask_shape.stroke_width = 0.0;
        let OpResult::Done(mask) = session.exec(AddObject {
            name: "CircleMask".into(),
            object: NewObject::Path(mask_shape),
            transform: Transform2D {
                translation: Vec2::new(20.0, 20.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add mask");
        };
        let OpResult::Done(clip) = session.exec(MakeClippingMask {
            ids: vec![content, mask],
        }) else {
            panic!("make clip");
        };

        let out = export_document_objects_to_svg(session.document(), &[clip], 0.0, None)
            .expect("svg export clip group");
        assert!(out.svg.contains("<clipPath id=\"clip-1\">"), "{}", out.svg);
        assert!(
            out.svg.contains("clip-path=\"url(#clip-1)\""),
            "{}",
            out.svg
        );
        // Mask green fill must NOT be emitted as a painted shape outside <clipPath>.
        assert!(!out.svg.contains("#00ff00"), "{}", out.svg);
        assert!((out.width - 80.0).abs() < 0.5, "got width={}", out.width);
        assert!((out.height - 80.0).abs() < 0.5, "got height={}", out.height);
    }
}
