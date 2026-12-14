//! Read-only world-space geometry extraction for future Smart Guides and snapping.

use duckx_geom::snap::SnapSegment;
use duckx_geom::{ParamCurve, ParamCurveExtrema, Point};

use crate::ObjectId;
use crate::data::{Document, Payload};
use crate::math::{Aabb, Vec2};

/// Extracted world-space snap targets for one document object.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectSnapGeometry {
    pub id: ObjectId,
    pub tight_aabb: Aabb,
    pub anchors: Vec<Point>,
    pub edge_centers: Vec<Point>,
    pub segments: Vec<SnapSegment>,
}

/// Extracts world-space tight bounds, anchors, and segments for `id`.
///
/// For `Payload::Path`, resolves corner radii and transforms into world coordinates using
/// [`Transform2D::to_affine`](crate::math::Transform2D::to_affine). Other payloads provide
/// their world AABB corners as snap points.
pub fn extract_object_snap_geometry(
    document: &Document,
    id: ObjectId,
) -> Option<ObjectSnapGeometry> {
    extract_object_snap_geometry_inner(document, id, true)
}

/// Extracts world-space tight bounds and anchors without allocating curve segments,
/// used when building [`SnapTargets`](crate::SnapTargets) (which indexes lines and anchors).
pub(crate) fn extract_object_snap_targets_geometry(
    document: &Document,
    id: ObjectId,
) -> Option<ObjectSnapGeometry> {
    extract_object_snap_geometry_inner(document, id, false)
}

fn extract_object_snap_geometry_inner(
    document: &Document,
    id: ObjectId,
    include_segments: bool,
) -> Option<ObjectSnapGeometry> {
    let object = document.object(id)?;
    let payload = document.payload_ref(object.payload())?;
    let transform = object.transform();

    match payload {
        Payload::Path(path) => {
            let affine = transform.to_affine(path.size());
            let resolved = path.resolved_geometry(transform.scale);
            let world_geom = resolved.transformed(affine);
            let bez = world_geom.to_bezpath();
            let r = duckx_geom::Shape::bounding_box(&bez);
            let tight_aabb = Aabb {
                min: Vec2::new(r.x0 as f32, r.y0 as f32),
                max: Vec2::new(r.x1 as f32, r.y1 as f32),
            };
            let mut anchors = Vec::new();
            let mut edge_centers = Vec::new();
            for sp in &world_geom.subpaths {
                for pt in &sp.points {
                    anchors.push(pt.anchor);
                }
                for i in 0..sp.segment_count() {
                    edge_centers.push(sp.segment(i).eval(0.5));
                }
            }
            let segments: Vec<SnapSegment> = if include_segments {
                bez.segments()
                    .map(|seg| SnapSegment {
                        bounds: seg.bounding_box(),
                        seg,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            Some(ObjectSnapGeometry {
                id,
                tight_aabb,
                anchors,
                edge_centers,
                segments,
            })
        }
        Payload::Line(line) => {
            let size = line.size();
            let s = transform.map_point(line.from, size);
            let e = transform.map_point(line.to, size);
            let sp = Point::new(f64::from(s.x), f64::from(s.y));
            let ep = Point::new(f64::from(e.x), f64::from(e.y));
            let mid = sp.lerp(ep, 0.5);
            let tight_aabb = Aabb {
                min: Vec2::new(s.x.min(e.x), s.y.min(e.y)),
                max: Vec2::new(s.x.max(e.x), s.y.max(e.y)),
            };
            Some(ObjectSnapGeometry {
                id,
                tight_aabb,
                anchors: vec![sp, ep],
                edge_centers: vec![mid],
                segments: Vec::new(),
            })
        }
        _ => {
            let tight_aabb = if matches!(payload, Payload::Group(_)) {
                crate::data::group_tight_aabb(document, id)?
            } else {
                transform.world_aabb(payload.size())
            };
            let size = payload.size();
            let corners = [
                Vec2::ZERO,
                Vec2::new(size.x, 0.0),
                size,
                Vec2::new(0.0, size.y),
            ];
            let anchors: Vec<Point> = corners
                .into_iter()
                .map(|c| {
                    let w = transform.map_point(c, size);
                    Point::new(f64::from(w.x), f64::from(w.y))
                })
                .collect();
            let edge_centers = vec![
                anchors[0].lerp(anchors[1], 0.5),
                anchors[1].lerp(anchors[2], 0.5),
                anchors[2].lerp(anchors[3], 0.5),
                anchors[3].lerp(anchors[0], 0.5),
                anchors[0].lerp(anchors[2], 0.5),
            ];
            Some(ObjectSnapGeometry {
                id,
                tight_aabb,
                anchors,
                edge_centers,
                segments: Vec::new(),
            })
        }
    }
}
