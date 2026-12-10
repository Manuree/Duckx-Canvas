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
            if let Some((_, conn)) = doc.connection_to_input(id, SocketKey::PATH) {
                hash_chain(doc, conn.from_object, seen, hasher);
            }
            if let Some((_, conn)) = doc.connection_to_input(id, SocketKey::FILL) {
                hash_chain(doc, conn.from_object, seen, hasher);
            }
            if let Some((_, conn)) = doc.connection_to_input(id, SocketKey::STROKE) {
                hash_chain(doc, conn.from_object, seen, hasher);
            }
            if let Some((_, conn)) = doc.connection_to_input(id, SocketKey::WIDTH) {
                hash_chain(doc, conn.from_object, seen, hasher);
            }
        }
        Payload::Node(node) if matches!(node.params, NodeParams::CreateOutline { .. }) => {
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
    let tight = path.tight_bounds();
    let pad = if path.stroke_width > 0.0 && path.stroke.a > 0.001 {
        path.stroke_width * 0.5 + 1.0
    } else {
        0.0
    };
    Aabb {
        min: Vec2::new(tight.min.x - pad, tight.min.y - pad),
        max: Vec2::new(tight.max.x + pad, tight.max.y + pad),
    }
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
        Payload::Node(node) if matches!(node.params, NodeParams::FillStroke { .. }) => {
            let Some((_, conn)) = doc.connection_to_input(id, SocketKey::PATH) else {
                return Err("Connect a Path".to_string());
            };
            let params = node.params.clone();
            let mut path = resolve_geometry(
                doc,
                conn.from_object,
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
    path.fill = paint.applied_fill();
    path.stroke = paint.stroke;
    path.stroke_width = paint.stroke_width;
}

fn wired_color(doc: &Document, node_id: ObjectId, key: SocketKey) -> Option<Rgba> {
    let (_, conn) = doc.connection_to_input(node_id, key)?;
    match doc.object_payload(conn.from_object)? {
        Payload::Text(text) if conn.from_socket == SocketKey::COLOR => Some(text.color),
        _ => None,
    }
}

fn wired_number(doc: &Document, node_id: ObjectId, key: SocketKey) -> Option<f32> {
    let (_, conn) = doc.connection_to_input(node_id, key)?;
    let value = doc
        .eval_lightweight_output(conn.from_object, conn.from_socket)?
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
        assert_eq!(painted.fill, Some(Rgba::BLACK));
        assert_eq!(painted.stroke, Rgba::BLACK);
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
        assert_eq!(painted.fill, Some(Rgba::TRANSPARENT));
    }

    #[test]
    fn raster_bounds_include_half_the_stroke() {
        let mut path = VectorPath::rectangle(40.0, 20.0, 0.0);
        path.stroke = Rgba::BLACK;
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
}
