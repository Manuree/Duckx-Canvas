//! Read-only world-space geometry extraction for future Smart Guides and snapping.

use duckx_geom::snap::SnapSegment;
use duckx_geom::{ParamCurveExtrema, Point, Rect};

use crate::ObjectId;
use crate::data::{Document, Payload};
use crate::math::{Aabb, Vec2};

/// Extracted world-space snap targets for one document object.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectSnapGeometry {
    pub id: ObjectId,
    pub tight_aabb: Aabb,
    pub anchors: Vec<Point>,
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
    let object = document.object(id)?;
    let payload = document.payload(object.payload())?;
    let transform = object.transform();
    let tight_aabb = document.object_tight_aabb(id)?;

    match payload {
        Payload::Path(path) => {
            let affine = transform.to_affine(path.size());
            let resolved = path.resolved_geometry(transform.scale);
            let world_geom = resolved.transformed(affine);
            let mut anchors = Vec::new();
            for sp in &world_geom.subpaths {
                for pt in &sp.points {
                    anchors.push(pt.anchor);
                }
            }
            let segments: Vec<SnapSegment> = world_geom
                .to_bezpath()
                .segments()
                .map(|seg| SnapSegment {
                    bounds: seg.bounding_box(),
                    seg,
                })
                .collect();
            Some(ObjectSnapGeometry {
                id,
                tight_aabb,
                anchors,
                segments,
            })
        }
        _ => {
            let size = payload.size();
            let corners = [
                Vec2::ZERO,
                Vec2::new(size.x, 0.0),
                size,
                Vec2::new(0.0, size.y),
            ];
            let anchors = corners
                .into_iter()
                .map(|c| {
                    let w = transform.map_point(c, size);
                    Point::new(f64::from(w.x), f64::from(w.y))
                })
                .collect();
            let _ = Rect::new(
                f64::from(tight_aabb.min.x),
                f64::from(tight_aabb.min.y),
                f64::from(tight_aabb.max.x),
                f64::from(tight_aabb.max.y),
            );
            Some(ObjectSnapGeometry {
                id,
                tight_aabb,
                anchors,
                segments: Vec::new(),
            })
        }
    }
}
