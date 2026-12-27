//! SVG parsing, `resvg`-backed rasterization, SVG-to-vector conversion, and SVG export.

use std::fmt::Write as _;

use duckx_core::{
    FillRule, PathData, Rgba, StrokeAlign, StrokeCap, StrokeJoin, Transform2D, Vec2, VectorPath,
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

fn paint_to_rgba(
    paint: &usvg::Paint,
    opacity: f32,
    tint: Option<Rgba>,
    skipped: &mut Vec<String>,
) -> Rgba {
    let base = match paint {
        usvg::Paint::Color(c) => Rgba::new(
            f32::from(c.red) / 255.0,
            f32::from(c.green) / 255.0,
            f32::from(c.blue) / 255.0,
            1.0,
        ),
        usvg::Paint::LinearGradient(g) => {
            push_skip_unique(skipped, "linearGradient approximated with first stop");
            g.stops()
                .first()
                .map(|s| {
                    let c = s.color();
                    Rgba::new(
                        f32::from(c.red) / 255.0,
                        f32::from(c.green) / 255.0,
                        f32::from(c.blue) / 255.0,
                        s.opacity().get(),
                    )
                })
                .unwrap_or(Rgba::BLACK)
        }
        usvg::Paint::RadialGradient(g) => {
            push_skip_unique(skipped, "radialGradient approximated with first stop");
            g.stops()
                .first()
                .map(|s| {
                    let c = s.color();
                    Rgba::new(
                        f32::from(c.red) / 255.0,
                        f32::from(c.green) / 255.0,
                        f32::from(c.blue) / 255.0,
                        s.opacity().get(),
                    )
                })
                .unwrap_or(Rgba::BLACK)
        }
        usvg::Paint::Pattern(_) => {
            push_skip_unique(skipped, "SVG pattern paint approximated");
            Rgba::BLACK
        }
    };
    let effective = match tint {
        Some(t) => Rgba::new(t.r, t.g, t.b, t.a * base.a * opacity),
        None => Rgba::new(base.r, base.g, base.b, base.a * opacity),
    };
    effective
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
    vec_path.fill = Some(match path.fill() {
        Some(fill) => paint_to_rgba(
            fill.paint(),
            (fill.opacity().get() * group_opacity).clamp(0.0, 1.0),
            tint,
            skipped,
        ),
        None => Rgba::TRANSPARENT,
    });

    if let Some(stroke) = path.stroke() {
        let scale = affine_avg_scale(full_affine);
        vec_path.stroke = paint_to_rgba(
            stroke.paint(),
            (stroke.opacity().get() * group_opacity).clamp(0.0, 1.0),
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

    let shift = vec_path.shift_to_origin();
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

    let mut items: Vec<(VectorPath, Transform2D)> = Vec::new();
    let mut visited = HashSet::new();
    for id in resolved {
        collect_svg_export_items(document, id, &mut visited, &mut items)?;
    }

    if items.is_empty() {
        return Err("No SVG-exportable vector objects found".to_string());
    }

    Ok(vector_paths_to_svg_with_options(&items, pad, background))
}

fn collect_svg_export_items(
    document: &duckx_core::Document,
    id: duckx_core::ObjectId,
    visited: &mut std::collections::HashSet<duckx_core::ObjectId>,
    out: &mut Vec<(VectorPath, Transform2D)>,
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
            out.push((path.clone(), transform));
        }
        duckx_core::Payload::Svg(svg) => {
            let Some(bytes) = document.asset_bytes(svg.asset) else {
                return Err("SVG asset data missing".to_string());
            };
            let tint = (!svg.preserve_colors).then_some(svg.color);
            let imported = svg_to_vector_in_world(&bytes, svg.width, svg.height, transform, tint)?;
            for (_, vp, xf) in imported.items {
                out.push((vp, xf));
            }
        }
        duckx_core::Payload::Line(line) => {
            push_line_as_svg_paths(line, transform, out);
        }
        duckx_core::Payload::Draw(draw) => {
            push_draw_as_svg_paths(draw, transform, out);
        }
        duckx_core::Payload::Group(_) => {
            if !visited.insert(id) {
                return Ok(());
            }
            for member in duckx_core::group_members(document, id) {
                collect_svg_export_items(document, member, visited, out)?;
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
    path.fill = Some(Rgba::TRANSPARENT);
    path.stroke = line.stroke;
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
        arrow.fill = Some(line.stroke);
        arrow.stroke = Rgba::TRANSPARENT;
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
        path.fill = Some(Rgba::TRANSPARENT);
        path.stroke = stroke.color;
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

fn vector_paths_to_svg_with_options(
    items: &[(VectorPath, Transform2D)],
    padding: f32,
    background: Option<Rgba>,
) -> SvgExportOutput {
    let mut world_geoms: Vec<(PathData, Option<PathData>, &VectorPath)> =
        Vec::with_capacity(items.len());
    let mut bounds: Option<duckx_geom::Rect> = None;

    for (path, transform) in items {
        let affine = transform.to_affine(path.size());
        let world = path.resolved_geometry(transform.scale).transformed(affine);
        if let Some(mut b) = world.tight_bounds().or_else(|| world.control_bounds()) {
            if path.stroke_align == StrokeAlign::Center
                && path.stroke_width > 0.0
                && path.stroke.a > 0.001
            {
                let inflate = f64::from(path.stroke_width * 0.5);
                b = b.inflate(inflate, inflate);
            }
            bounds = Some(match bounds {
                Some(acc) => acc.union(b),
                None => b,
            });
        }
        let world_stroke = if path.stroke_align != StrokeAlign::Center
            && path.stroke_width > 0.0
            && path.stroke.a > 0.001
        {
            path.resolved_stroke_geometry(transform.scale)
                .map(|g| g.transformed(affine))
        } else {
            None
        };
        if let Some(ws) = &world_stroke
            && let Some(b) = ws.tight_bounds().or_else(|| ws.control_bounds())
        {
            bounds = Some(match bounds {
                Some(acc) => acc.union(b),
                None => b,
            });
        }
        world_geoms.push((world, world_stroke, path));
    }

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

    let mut svg = String::new();
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w:.4} {h:.4}" width="{w:.4}" height="{h:.4}">"#
    );

    if let Some(bg) = background
        && bg.a > 0.001
    {
        let bg_hex = rgba_hex(bg);
        if bg.a < 0.999 {
            let _ = writeln!(
                svg,
                r#"  <rect width="100%" height="100%" fill="{bg_hex}" fill-opacity="{:.4}"/>"#,
                bg.a
            );
        } else {
            let _ = writeln!(
                svg,
                r#"  <rect width="100%" height="100%" fill="{bg_hex}"/>"#
            );
        }
    }

    for (world, world_stroke, style) in world_geoms {
        let shifted = world.transformed(shift);
        let d = shifted.to_svg_d();
        if d.is_empty() && world_stroke.is_none() {
            continue;
        }
        let fill_rule = match shifted.fill_rule {
            FillRule::EvenOdd => "evenodd",
            FillRule::NonZero => "nonzero",
        };
        let (fill_attr, fill_opacity) = match style.fill {
            Some(c) if c.a > 0.001 => (rgba_hex(c), Some(c.a)),
            Some(_) => ("none".to_string(), None),
            None => ("#4c8dff".to_string(), None),
        };

        if let Some(ws) = world_stroke {
            if !d.is_empty() && fill_attr != "none" {
                let _ = write!(
                    svg,
                    r#"  <path d="{d}" fill="{fill_attr}" fill-rule="{fill_rule}""#
                );
                if let Some(op) = fill_opacity
                    && op < 0.999
                {
                    let _ = write!(svg, r#" fill-opacity="{op:.4}""#);
                }
                svg.push_str("/>\n");
            }
            let ws_shifted = ws.transformed(shift);
            let stroke_d = ws_shifted.to_svg_d();
            if !stroke_d.is_empty() {
                let stroke_hex = rgba_hex(style.stroke);
                let stroke_fill_rule = match ws_shifted.fill_rule {
                    FillRule::EvenOdd => "evenodd",
                    FillRule::NonZero => "nonzero",
                };
                let _ = write!(
                    svg,
                    r#"  <path d="{stroke_d}" fill="{stroke_hex}" fill-rule="{stroke_fill_rule}""#
                );
                if style.stroke.a < 0.999 {
                    let _ = write!(svg, r#" fill-opacity="{:.4}""#, style.stroke.a);
                }
                svg.push_str("/>\n");
            }
            continue;
        }

        let _ = write!(
            svg,
            r#"  <path d="{d}" fill="{fill_attr}" fill-rule="{fill_rule}""#
        );
        if let Some(op) = fill_opacity
            && op < 0.999
        {
            let _ = write!(svg, r#" fill-opacity="{op:.4}""#);
        }
        if style.stroke_width > 0.0 && style.stroke.a > 0.001 {
            let stroke_hex = rgba_hex(style.stroke);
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
                svg,
                r#" stroke="{stroke_hex}" stroke-width="{:.4}" stroke-linecap="{cap}" stroke-linejoin="{join}""#,
                style.stroke_width
            );
            if style.stroke.a < 0.999 {
                let _ = write!(svg, r#" stroke-opacity="{:.4}""#, style.stroke.a);
            }
            if style.border_dashed {
                let _ = write!(
                    svg,
                    r#" stroke-dasharray="{:.4} {:.4}""#,
                    style.border_dash_length, style.border_dash_gap
                );
            }
        }
        svg.push_str("/>\n");
    }

    svg.push_str("</svg>\n");
    SvgExportOutput {
        svg,
        width: w as f32,
        height: h as f32,
    }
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
        assert_eq!(circle.fill, Some(Rgba::TRANSPARENT));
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
            imported
                .skipped
                .iter()
                .any(|s| s.contains("linearGradient"))
        );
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
        inner_rect.fill = Some(Rgba::new(0.0, 0.5, 1.0, 1.0));
        inner_rect.stroke = Rgba::new(1.0, 0.0, 0.0, 1.0);
        inner_rect.stroke_width = 6.0;
        inner_rect.stroke_align = StrokeAlign::Inner;

        let inner_svg = vector_paths_to_svg(&[(inner_rect, Transform2D::IDENTITY)]);
        assert!(inner_svg.contains(r#"viewBox="0 0 100.0000 40.0000""#));
        assert!(inner_svg.contains(r##"fill="#ff0000""##));
        assert!(!inner_svg.contains("stroke="));

        let mut outer_rect = VectorPath::rectangle(100.0, 40.0, 0.0);
        outer_rect.fill = Some(Rgba::TRANSPARENT);
        outer_rect.stroke = Rgba::new(1.0, 0.0, 0.0, 1.0);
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
        child_path.fill = Some(Rgba::new(0.0, 1.0, 0.0, 1.0));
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
}
