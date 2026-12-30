//! Fill & Stroke paints a vector path without changing the source object.
//!
//! Geometry comes from a canvas path, a Create Outline node, or another Fill & Stroke
//! node. The node's fill, stroke, and stroke width replace the paint. Connected canvas
//! paths receive that result through [`duckx_core::Session::overwrite_styled_path_from_node`].

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use duckx_core::{
    Aabb, Document, FillRule, NodeParams, ObjectId, PathData, Payload, Rgba, SocketKey, Vec2,
    VectorPath,
};

use crate::rasterize::RasterTextFont;
use crate::text_outline::text_to_vector_local_opts;

const MAX_STROKE_WIDTH: f32 = 255.0;
const MAX_CHAIN: usize = 32;

/// Authored fill, stroke, and stroke width for one Fill & Stroke node.
///
/// A connected color or number replaces the matching field. `fill_on` stays a body
/// toggle: a wired fill color turns the fill on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillStrokePaint {
    pub fill: Rgba,
    pub fill_on: bool,
    pub stroke: Rgba,
    pub stroke_width: f32,
}

impl FillStrokePaint {
    pub fn applied_fill(self) -> Option<Rgba> {
        if self.fill_on {
            Some(self.fill)
        } else {
            Some(Rgba::TRANSPARENT)
        }
    }
}

/// Reads the paint a Fill & Stroke node will apply, including wired overrides.
pub fn fill_stroke_paint(
    doc: &Document,
    node_id: ObjectId,
    params: &NodeParams,
) -> FillStrokePaint {
    let NodeParams::FillStroke {
        fill_r,
        fill_g,
        fill_b,
        fill_a,
        fill_on,
        stroke_r,
        stroke_g,
        stroke_b,
        stroke_a,
        stroke_width,
    } = params
    else {
        return FillStrokePaint {
            fill: Rgba::BLACK,
            fill_on: true,
            stroke: Rgba::BLACK,
            stroke_width: 2.0,
        };
    };
    let wired_fill = wired_color(doc, node_id, SocketKey::FILL);
    let fill = wired_fill.unwrap_or_else(|| rgba(*fill_r, *fill_g, *fill_b, *fill_a));
    FillStrokePaint {
        fill,
        fill_on: *fill_on || wired_fill.is_some(),
        stroke: wired_color(doc, node_id, SocketKey::STROKE)
            .unwrap_or_else(|| rgba(*stroke_r, *stroke_g, *stroke_b, *stroke_a)),
        stroke_width: wired_number(doc, node_id, SocketKey::WIDTH)
            .unwrap_or(*stroke_width)
            .clamp(0.0, MAX_STROKE_WIDTH),
    }
}

/// Generation stamp covering this node and the path chain that feeds it.
pub fn fill_stroke_source_stamp(doc: &Document, node_id: ObjectId) -> u64 {
    let mut hasher = DefaultHasher::new();
    let mut seen = HashSet::new();
    hash_chain(doc, node_id, &mut seen, &mut hasher);
    hasher.finish()
}

fn hash_chain(
    doc: &Document,
    id: ObjectId,
    seen: &mut HashSet<ObjectId>,
    hasher: &mut DefaultHasher,
) {
    if seen.len() >= MAX_CHAIN || !seen.insert(id) {
        return;
    }
    id.hash(hasher);
    doc.object(id)
        .map(|object| object.generation())
        .hash(hasher);
    let Some(payload) = doc.object_payload(id) else {
        return;
    };
    match payload {
        Payload::Node(node) if matches!(node.params, NodeParams::FillStroke { .. }) => {
            for key in [
                SocketKey::PATH,
                SocketKey::FILL,
                SocketKey::STROKE,
                SocketKey::WIDTH,
            ] {
                if let Some((_, conn)) = doc.connection_to_input(id, key) {
                    hash_chain(doc, conn.from_object, seen, hasher);
                }
                if let Some((from_object, _)) = doc.effective_input(id, key) {
                    hash_chain(doc, from_object, seen, hasher);
                }
            }
            let _ = node;
        }
        Payload::Node(node) if matches!(node.params, NodeParams::Reroute) => {
            if let Some((_, conn)) = doc.connection_to_input(id, SocketKey::INPUT) {
                hash_chain(doc, conn.from_object, seen, hasher);
            }
        }
        Payload::Node(node) if matches!(node.params, NodeParams::IfElse { .. }) => {
            node.params.eval_hash(hasher);
            for key in [SocketKey::CONDITION, SocketKey::TRUE, SocketKey::FALSE] {
                if let Some((_, conn)) = doc.connection_to_input(id, key) {
                    hash_chain(doc, conn.from_object, seen, hasher);
                }
            }
        }
        Payload::Node(node) if matches!(node.params, NodeParams::CreateOutline { .. }) => {
            if let Some((_, conn)) = doc.connection_to_input(id, SocketKey::TEXT) {
                hash_chain(doc, conn.from_object, seen, hasher);
            }
            if let Some((text_id, _)) = doc.connected_text_source(id) {
                hash_chain(doc, text_id, seen, hasher);
            }
            let _ = node;
        }
        _ => {}
    }
}

/// Bitmap window for a painted path. Includes the stroke, which sits half its width outside the fill.
pub(crate) fn fill_stroke_raster_bounds(path: &VectorPath) -> Aabb {
    let mut aabb = path.tight_bounds();
    let pad = path.stroke_outward_pad();
    let pad = if pad > 0.0 { pad + 1.0 } else { 0.0 };
    aabb = Aabb {
        min: Vec2::new(aabb.min.x - pad, aabb.min.y - pad),
        max: Vec2::new(aabb.max.x + pad, aabb.max.y + pad),
    };
    if path.stroke_align == duckx_core::StrokeAlign::Outer
        && let Some(stroke_geom) = path.resolved_stroke_geometry(Vec2::new(1.0, 1.0))
        && let Some(r) = stroke_geom.tight_bounds()
    {
        aabb = Aabb {
            min: Vec2::new(
                aabb.min.x.min(r.x0 as f32 - 1.0),
                aabb.min.y.min(r.y0 as f32 - 1.0),
            ),
            max: Vec2::new(
                aabb.max.x.max(r.x1 as f32 + 1.0),
                aabb.max.y.max(r.y1 as f32 + 1.0),
            ),
        };
    }
    aabb
}

/// Local-space path with this node's paint applied and bounds shifted to the origin.
pub fn styled_path_from_fill_stroke(
    doc: &Document,
    node_id: ObjectId,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> Result<VectorPath, String> {
    let mut seen = HashSet::new();
    let mut path = resolve_geometry(
        doc,
        node_id,
        &mut seen,
        default_font_family,
        extra_fonts,
        true,
    )?;
    path.shift_to_origin();
    if !path.is_valid() {
        return Err("Path is empty".to_string());
    }
    Ok(path)
}

fn resolve_geometry(
    doc: &Document,
    id: ObjectId,
    seen: &mut HashSet<ObjectId>,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
    apply_own_paint: bool,
) -> Result<VectorPath, String> {
    if seen.len() >= MAX_CHAIN || !seen.insert(id) {
        return Err("Path loop".to_string());
    }
    let Some(payload) = doc.object_payload(id) else {
        return Err("Connect a Path".to_string());
    };
    match payload {
        Payload::Path(path) if path.is_valid() => Ok(path),
        Payload::Node(node) if matches!(node.params, NodeParams::CreateOutline { .. }) => {
            outline_path(doc, id, default_font_family, extra_fonts)
        }
        Payload::Node(node) => match &node.params {
            NodeParams::Ai(ai) => {
                if ai.last_svg.trim().is_empty() {
                    return Err("Run AI node (SVG output) first".to_string());
                }
                crate::svg::svg_to_compound_vector_path(ai.last_svg.as_bytes())
            }
            NodeParams::FillStroke { .. } => {
                let Some((from_object, _)) = doc.effective_input(id, SocketKey::PATH) else {
                    return Err("Connect a Path".to_string());
                };
                let params = node.params.clone();
                let mut path = resolve_geometry(
                    doc,
                    from_object,
                    seen,
                    default_font_family,
                    extra_fonts,
                    false,
                )?;
                if apply_own_paint {
                    apply_paint(doc, id, &params, &mut path);
                }
                Ok(path)
            }
            _ => Err("Connect a Path".to_string()),
        },
        _ => Err("Connect a Path".to_string()),
    }
}

fn outline_path(
    doc: &Document,
    outline_id: ObjectId,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> Result<VectorPath, String> {
    let Some((_, text)) = doc.connected_text_source(outline_id) else {
        return Err("Connect a Text source".to_string());
    };
    let imported = text_to_vector_local_opts(&text, default_font_family, extra_fonts, false)?;
    let mut geoms = Vec::new();
    let mut carrier = None;
    for (_, path, _) in imported.items {
        if carrier.is_none() {
            carrier = Some(path.clone());
        }
        geoms.push(path.geometry);
    }
    let rule = carrier
        .as_ref()
        .map(|path| path.fill_rule())
        .unwrap_or(FillRule::NonZero);
    let geometry =
        PathData::make_compound(geoms, rule).ok_or_else(|| "Path is empty".to_string())?;
    let mut path = carrier.unwrap_or_else(|| VectorPath::from_geometry(geometry.clone()));
    path.geometry = geometry;
    Ok(path)
}

fn apply_paint(doc: &Document, node_id: ObjectId, params: &NodeParams, path: &mut VectorPath) {
    let paint = fill_stroke_paint(doc, node_id, params);
    path.fill = paint.applied_fill().map(duckx_core::Paint::Solid);
    path.stroke = duckx_core::Paint::Solid(paint.stroke);
    path.stroke_width = paint.stroke_width;
}

fn wired_color(doc: &Document, node_id: ObjectId, key: SocketKey) -> Option<Rgba> {
    let (from_object, from_socket) = doc.effective_input(node_id, key)?;
    doc.eval_color_output(from_object, from_socket)
}

fn wired_number(doc: &Document, node_id: ObjectId, key: SocketKey) -> Option<f32> {
    let (from_object, from_socket) = doc.effective_input(node_id, key)?;
    let value = doc
        .eval_lightweight_output(from_object, from_socket)?
        .as_number()?;
    value.is_finite().then_some(value)
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> Rgba {
    Rgba::new(unit(r), unit(g), unit(b), unit(a))
}

fn unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{NodeKind, NodePayload, Transform2D};

    #[test]
    fn paints_a_connected_path_and_keeps_its_geometry() {
        let mut doc = Document::new();
        let source = doc
            .add_path(
                "Source",
                VectorPath::rectangle(40.0, 20.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let node_id = doc
            .add_node(
                "Fill",
                NodePayload::new(NodeKind::FillStroke),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(source, SocketKey::PATH, node_id, SocketKey::PATH)
            .unwrap();

        let painted = styled_path_from_fill_stroke(&doc, node_id, "Google Sans", &[]).unwrap();
        assert!(painted.is_valid());
        assert_eq!(painted.contour_count(), 1);
        assert_eq!(painted.fill, Some(duckx_core::Paint::BLACK));
        assert_eq!(painted.stroke, duckx_core::Paint::BLACK);
        assert!((painted.stroke_width - 2.0).abs() < 1e-4);
        assert!(painted.tight_bounds().min.x.abs() < 1e-3);
        assert!(painted.tight_bounds().min.y.abs() < 1e-3);
    }

    #[test]
    fn fill_off_writes_a_transparent_fill() {
        let mut doc = Document::new();
        let source = doc
            .add_path(
                "Source",
                VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let mut params = NodeParams::default_for(NodeKind::FillStroke);
        if let NodeParams::FillStroke { fill_on, .. } = &mut params {
            *fill_on = false;
        }
        let node_id = doc
            .add_node(
                "Fill",
                NodePayload::from_params(params, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(source, SocketKey::PATH, node_id, SocketKey::PATH)
            .unwrap();
        let painted = styled_path_from_fill_stroke(&doc, node_id, "Google Sans", &[]).unwrap();
        assert_eq!(painted.fill, Some(duckx_core::Paint::TRANSPARENT));
    }

    #[test]
    fn raster_bounds_include_half_the_stroke() {
        let mut path = VectorPath::rectangle(40.0, 20.0, 0.0);
        path.stroke = duckx_core::Paint::BLACK;
        path.stroke_width = 5.2;
        let bounds = fill_stroke_raster_bounds(&path);
        let pad = 5.2 * 0.5 + 1.0;
        assert!((bounds.min.x - (0.0 - pad)).abs() < 1e-3);
        assert!((bounds.min.y - (0.0 - pad)).abs() < 1e-3);
        assert!((bounds.max.x - (40.0 + pad)).abs() < 1e-3);
        assert!((bounds.max.y - (20.0 + pad)).abs() < 1e-3);
    }

    #[test]
    fn missing_path_input_is_an_error() {
        let mut doc = Document::new();
        let node_id = doc
            .add_node(
                "Fill",
                NodePayload::new(NodeKind::FillStroke),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let err = styled_path_from_fill_stroke(&doc, node_id, "Google Sans", &[]).unwrap_err();
        assert_eq!(err, "Connect a Path");
    }

    #[test]
    fn fill_stroke_via_node_group_matches_direct_text_and_color_input() {
        use duckx_core::{NodeGroupData, SocketDir, SocketType};

        let mut direct_doc = Document::new();
        let mut text = duckx_core::Text::new("Hi");
        text.color = Rgba::new(0.8, 0.15, 0.25, 1.0);
        text.font_size = 36.0;
        let t_direct = direct_doc
            .add_text("T", text.clone(), Transform2D::IDENTITY, None)
            .unwrap();
        let out_direct = direct_doc
            .add_node(
                "Outline",
                NodePayload::new(NodeKind::CreateOutline),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let fill_direct = direct_doc
            .add_node(
                "Fill",
                NodePayload::new(NodeKind::FillStroke),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        direct_doc
            .connect(t_direct, SocketKey::TEXT, out_direct, SocketKey::TEXT)
            .unwrap();
        direct_doc
            .connect(out_direct, SocketKey::PATH, fill_direct, SocketKey::PATH)
            .unwrap();
        direct_doc
            .connect(t_direct, SocketKey::COLOR, fill_direct, SocketKey::FILL)
            .unwrap();
        let direct_path =
            styled_path_from_fill_stroke(&direct_doc, fill_direct, "Google Sans", &[]).unwrap();

        let mut group_doc = Document::new();
        let t_group = group_doc
            .add_text("T", text, Transform2D::IDENTITY, None)
            .unwrap();
        let group = group_doc
            .add_node(
                "Group",
                NodePayload::new(NodeKind::NodeGroup),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let gin = group_doc
            .add_node(
                "Group Input",
                NodePayload::new(NodeKind::GroupInput),
                Transform2D::IDENTITY,
                Some(group),
            )
            .unwrap();
        let gout = group_doc
            .add_node(
                "Group Output",
                NodePayload::new(NodeKind::GroupOutput),
                Transform2D::IDENTITY,
                Some(group),
            )
            .unwrap();
        let out_in = group_doc
            .add_node(
                "Outline",
                NodePayload::new(NodeKind::CreateOutline),
                Transform2D::IDENTITY,
                Some(group),
            )
            .unwrap();
        let fill_in = group_doc
            .add_node(
                "Fill",
                NodePayload::new(NodeKind::FillStroke),
                Transform2D::IDENTITY,
                Some(group),
            )
            .unwrap();
        let mut data = NodeGroupData::default();
        let k_text = data
            .add_custom_port(SocketDir::In, SocketType::Text, "Text")
            .unwrap();
        let k_col = data
            .add_custom_port(SocketDir::In, SocketType::Color, "Color")
            .unwrap();
        let k_path = data
            .add_custom_port(SocketDir::Out, SocketType::Path, "Path")
            .unwrap();
        let duckx_core::Payload::Node(mut gp) = group_doc.object_payload(group).unwrap() else {
            panic!();
        };
        gp.params = NodeParams::NodeGroup(data);
        group_doc.replace_payload(group, duckx_core::Payload::Node(gp));

        group_doc
            .connect(t_group, SocketKey::TEXT, group, k_text)
            .unwrap();
        group_doc
            .connect(t_group, SocketKey::COLOR, group, k_col)
            .unwrap();
        group_doc
            .connect(gin, k_text, out_in, SocketKey::TEXT)
            .unwrap();
        group_doc
            .connect(out_in, SocketKey::PATH, fill_in, SocketKey::PATH)
            .unwrap();
        group_doc
            .connect(gin, k_col, fill_in, SocketKey::FILL)
            .unwrap();
        group_doc
            .connect(fill_in, SocketKey::PATH, gout, k_path)
            .unwrap();
        let outer_fill = group_doc
            .add_node(
                "OuterFill",
                NodePayload::new(NodeKind::FillStroke),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        group_doc
            .connect(group, k_path, outer_fill, SocketKey::PATH)
            .unwrap();
        group_doc
            .connect(t_group, SocketKey::COLOR, outer_fill, SocketKey::FILL)
            .unwrap();

        let grouped_inner =
            styled_path_from_fill_stroke(&group_doc, fill_in, "Google Sans", &[]).unwrap();
        assert_eq!(grouped_inner.fill, direct_path.fill);
        assert_eq!(grouped_inner.stroke, direct_path.stroke);
        assert_eq!(grouped_inner.contour_count(), direct_path.contour_count());
        assert_eq!(grouped_inner.tight_bounds(), direct_path.tight_bounds());

        let grouped_outer =
            styled_path_from_fill_stroke(&group_doc, outer_fill, "Google Sans", &[]).unwrap();
        assert_eq!(grouped_outer.fill, direct_path.fill);
        assert_eq!(grouped_outer.contour_count(), direct_path.contour_count());
        assert_eq!(grouped_outer.tight_bounds(), direct_path.tight_bounds());
    }

    #[test]
    fn ai_node_outputs_path_to_vector_path_and_fill_stroke() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80">
            <rect x="10" y="10" width="40" height="30" fill="#ff0000"/>
            <rect x="70" y="30" width="40" height="40" fill="#00ff00"/>
        </svg>"##;

        let compound = crate::svg::svg_to_compound_vector_path(svg.as_bytes()).unwrap();
        assert_eq!(compound.contour_count(), 2);
        let bounds = compound.tight_bounds();
        assert!((bounds.width() - 100.0).abs() < 1.0, "w={}", bounds.width());
        assert!((bounds.height() - 60.0).abs() < 1.0, "h={}", bounds.height());

        let mut doc = Document::new();
        let ai_id = doc
            .add_node(
                "AI",
                NodePayload::from_params(
                    NodeParams::Ai(duckx_core::AiNodeParams {
                        last_svg: svg.to_string(),
                        ..Default::default()
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let path_id = doc
            .add_path(
                "Target",
                VectorPath::from_geometry(compound.geometry.clone()),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(ai_id, SocketKey::PATH, path_id, SocketKey::PATH)
            .unwrap();
        assert_eq!(doc.connected_path_targets(ai_id), vec![path_id]);

        let fs_id = doc
            .add_node(
                "FillStroke",
                NodePayload::new(NodeKind::FillStroke),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(ai_id, SocketKey::PATH, fs_id, SocketKey::PATH)
            .unwrap();
        let styled = styled_path_from_fill_stroke(&doc, fs_id, "Google Sans", &[]).unwrap();
        assert_eq!(styled.contour_count(), 2);
    }
}
