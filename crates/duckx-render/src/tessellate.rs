//! Lyon fill cache keyed by object generation and quantized zoom (ROADMAP 2.10).

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use duckx_core::{
    Document, FillRule, FlowEnd, FlowGeometry, ObjectId, PathData, Payload, StrokeAlign, Vec2,
    VectorPath,
};
use lyon_path::Path;
use lyon_path::math::point;
use lyon_tessellation::geometry_builder::simple_builder;
use lyon_tessellation::{FillOptions, FillRule as LyonFillRule, FillTessellator, VertexBuffers};

/// Local-space fill mesh. World translation is applied by the caller.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct MeshKey {
    id: ObjectId,
    generation: u64,
    zoom_bucket: i32,
}

/// Builds each local mesh once per `(ObjectId, generation, zoom bucket)`.
#[derive(Debug, Default)]
pub struct TessellationCache {
    meshes: HashMap<MeshKey, Mesh>,
    builds: u64,
}

impl TessellationCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn build_count(&self) -> u64 {
        self.builds
    }

    pub fn len(&self) -> usize {
        self.meshes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.meshes.is_empty()
    }

    pub fn clear(&mut self) {
        self.meshes.clear();
    }

    /// Drops cached meshes for deleted objects or superseded generations.
    pub fn retain_live(&mut self, document: &Document) {
        self.meshes.retain(|key, _| {
            document
                .object(key.id)
                .is_some_and(|object| object.generation() == key.generation)
        });
    }

    /// Returns the local fill mesh for a path, building it on a cache miss.
    ///
    /// Image objects have no path mesh. A pure translation keeps the same
    /// generation, so the previously built mesh is returned.
    pub fn mesh(&mut self, document: &Document, id: ObjectId, zoom: f32) -> Option<&Mesh> {
        let object = document.object(id)?;
        let Payload::Path(path) = document.payload(object.payload())? else {
            return None;
        };
        let size = path.size();
        if size.x <= 0.0 || size.y <= 0.0 {
            return None;
        }
        let key = MeshKey {
            id,
            generation: object.generation(),
            zoom_bucket: zoom_bucket(zoom),
        };
        if !self.meshes.contains_key(&key) {
            let mesh = tessellate_path(&path, object.transform().scale, zoom)?;
            self.builds += 1;
            self.meshes.insert(key, mesh);
        }
        self.meshes.get(&key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PathGeoKey {
    id: ObjectId,
    generation: u64,
}

/// Caches fillet-resolved local [`PathData`] per `(ObjectId, generation)`.
///
/// Vector-path frontends (such as GPUI's `PathBuilder`) reuse this geometry across
/// pure translations and camera pan/zoom without re-running corner fillet math.
#[derive(Debug, Default)]
pub struct PathGeometryCache {
    entries: HashMap<PathGeoKey, Arc<PathData>>,
    stroke_entries: HashMap<PathGeoKey, Option<Arc<PathData>>>,
    /// Resolved flow curves keyed by the flow id and a hash of its targets and style.
    /// Target motion does not bump the flow's generation, so the hash is the key.
    flows: HashMap<ObjectId, (u64, FlowGeometry)>,
    builds: u64,
}

impl PathGeometryCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn build_count(&self) -> u64 {
        self.builds
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.stroke_entries.clear();
        self.flows.clear();
    }

    /// Drops cached entries for deleted objects or superseded generations.
    pub fn retain_live(&mut self, document: &Document) {
        self.entries.retain(|key, _| {
            document
                .object(key.id)
                .is_some_and(|object| object.generation() == key.generation)
        });
        self.stroke_entries.retain(|key, _| {
            document
                .object(key.id)
                .is_some_and(|object| object.generation() == key.generation)
        });
        self.flows.retain(|id, _| document.object(*id).is_some());
    }

    /// Returns cached fillet-resolved geometry for `id`, computing it on a cache miss.
    pub fn resolved_geometry(
        &mut self,
        document: &Document,
        id: ObjectId,
    ) -> Option<Arc<PathData>> {
        let object = document.object(id)?;
        let Payload::Path(path) = document.payload(object.payload())? else {
            return None;
        };
        let key = PathGeoKey {
            id,
            generation: object.generation(),
        };
        if let Some(geom) = self.entries.get(&key) {
            return Some(Arc::clone(geom));
        }
        let geom = Arc::new(
            path.resolved_geometry(object.transform().scale)
                .into_owned(),
        );
        self.builds += 1;
        self.entries.insert(key, Arc::clone(&geom));
        Some(geom)
    }

    /// Returns cached local-space stroke band geometry for `Inner` / `Outer` aligned paths.
    ///
    /// Returns `None` for `Center` strokes, invisible/zero-width strokes, or paths with no closed
    /// contours. May return `Some(empty)` when a degenerate closed path has an empty inner band.
    pub fn resolved_stroke_geometry(
        &mut self,
        document: &Document,
        id: ObjectId,
    ) -> Option<Arc<PathData>> {
        let object = document.object(id)?;
        let Payload::Path(path) = document.payload(object.payload())? else {
            return None;
        };
        if path.stroke_align == StrokeAlign::Center
            || !path.stroke_width.is_finite()
            || path.stroke_width <= 0.0
            || !path.stroke.is_visible()
            || !path.has_closed_contours()
        {
            return None;
        }
        let key = PathGeoKey {
            id,
            generation: object.generation(),
        };
        if let Some(cached) = self.stroke_entries.get(&key) {
            return cached.as_ref().map(Arc::clone);
        }
        let geom = path
            .resolved_stroke_geometry(object.transform().scale)
            .map(Arc::new);
        self.builds += 1;
        self.stroke_entries
            .insert(key, geom.as_ref().map(Arc::clone));
        geom
    }

    /// Resolved world curve for flow `id`, reused while its targets and style stay put.
    pub fn flow_geometry(&mut self, document: &Document, id: ObjectId) -> Option<FlowGeometry> {
        let key = flow_cache_key(document, id)?;
        if let Some((cached, geometry)) = self.flows.get(&id)
            && *cached == key
        {
            return Some(*geometry);
        }
        let geometry = document.resolve_flow(id)?;
        self.builds += 1;
        self.flows.insert(id, (key, geometry));
        Some(geometry)
    }
}

fn hash_f32(hasher: &mut DefaultHasher, value: f32) {
    value.to_bits().hash(hasher);
}

fn flow_cache_key(document: &Document, id: ObjectId) -> Option<u64> {
    let object = document.object(id)?;
    let Payload::Flow(flow) = document.object_payload_ref(id)? else {
        return None;
    };
    let mut hasher = DefaultHasher::new();
    let color = flow.stroke;
    hash_f32(&mut hasher, color.r);
    hash_f32(&mut hasher, color.g);
    hash_f32(&mut hasher, color.b);
    hash_f32(&mut hasher, color.a);
    hash_f32(&mut hasher, flow.stroke_width);
    flow.stroke_dashed.hash(&mut hasher);
    hash_f32(&mut hasher, flow.stroke_dash_length);
    hash_f32(&mut hasher, flow.stroke_dash_gap);
    flow.arrow_start.hash(&mut hasher);
    flow.arrow_end.hash(&mut hasher);
    hash_f32(&mut hasher, flow.arrow_size_ratio);
    flow.label.hash(&mut hasher);
    hash_f32(&mut hasher, object.transform().translation.x);
    hash_f32(&mut hasher, object.transform().translation.y);
    hash_flow_end(&mut hasher, document, &flow.start);
    hash_flow_end(&mut hasher, document, &flow.end);
    Some(hasher.finish())
}

fn hash_flow_end(hasher: &mut DefaultHasher, document: &Document, end: &FlowEnd) {
    match end {
        FlowEnd::Canvas(point) => {
            0u8.hash(hasher);
            hash_f32(hasher, point.x);
            hash_f32(hasher, point.y);
        }
        FlowEnd::Object {
            target,
            anchor,
            pointer,
        } => {
            1u8.hash(hasher);
            target.index().hash(hasher);
            target.generation().hash(hasher);
            anchor.spec().hash(hasher);
            if let Some(pointer) = pointer {
                hash_f32(hasher, pointer.u);
                hash_f32(hasher, pointer.v);
                pointer.note.hash(hasher);
            }
            if let Some(object) = document.object(*target) {
                let transform = object.transform();
                hash_f32(hasher, transform.translation.x);
                hash_f32(hasher, transform.translation.y);
                hash_f32(hasher, transform.rotation);
                hash_f32(hasher, transform.scale.x);
                hash_f32(hasher, transform.scale.y);
                object.generation().hash(hasher);
            }
            if let Some(payload) = document.object_payload_ref(*target) {
                let size = payload.size();
                hash_f32(hasher, size.x);
                hash_f32(hasher, size.y);
            }
        }
    }
}

fn zoom_bucket(zoom: f32) -> i32 {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    (zoom * 16.0).round() as i32
}

fn tessellate_path(path: &VectorPath, scale: Vec2, zoom: f32) -> Option<Mesh> {
    let resolved = path.resolved_geometry(scale);
    if !resolved.is_valid() {
        return None;
    }
    let mut builder = Path::builder();
    for sp in &resolved.subpaths {
        if sp.points.len() < 2 {
            continue;
        }
        let start = sp.points[0].anchor;
        builder.begin(point(start.x as f32, start.y as f32));
        let count = sp.points.len();
        let segments = if sp.closed { count } else { count - 1 };
        for index in 0..segments {
            let current = &sp.points[index];
            let next = &sp.points[(index + 1) % count];
            let to = point(next.anchor.x as f32, next.anchor.y as f32);
            if current.handle_out.is_none() && next.handle_in.is_none() {
                builder.line_to(to);
            } else {
                let c1 = current
                    .handle_out
                    .map_or(current.anchor, |off| current.anchor + off);
                let c2 = next.handle_in.map_or(next.anchor, |off| next.anchor + off);
                builder.cubic_bezier_to(
                    point(c1.x as f32, c1.y as f32),
                    point(c2.x as f32, c2.y as f32),
                    to,
                );
            }
        }
        builder.end(sp.closed);
    }
    let built_path = builder.build();
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let lyon_rule = match resolved.fill_rule {
        FillRule::EvenOdd => LyonFillRule::EvenOdd,
        FillRule::NonZero => LyonFillRule::NonZero,
    };
    let mut buffers: VertexBuffers<lyon_path::math::Point, u16> = VertexBuffers::new();
    FillTessellator::new()
        .tessellate_path(
            &built_path,
            &FillOptions::tolerance(0.25 / zoom).with_fill_rule(lyon_rule),
            &mut simple_builder(&mut buffers),
        )
        .ok()?;
    if buffers.vertices.is_empty() {
        return None;
    }
    Some(Mesh {
        vertices: buffers
            .vertices
            .into_iter()
            .map(|vertex| [vertex.x, vertex.y])
            .collect(),
        indices: buffers.indices.into_iter().map(u32::from).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{Transform2D, Vec2, VectorPath};

    fn rect(doc: &mut Document) -> ObjectId {
        doc.add_path(
            "box",
            VectorPath::rectangle(20.0, 10.0, 0.0),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap()
    }

    #[test]
    fn translate_reuses_the_mesh_and_zoom_rebuilds_it() {
        let mut doc = Document::new();
        let id = rect(&mut doc);
        let mut cache = TessellationCache::new();
        let first = cache.mesh(&doc, id, 1.0).unwrap().clone();
        assert!(!first.vertices.is_empty());
        assert_eq!(cache.build_count(), 1);
        let generation = doc.object(id).unwrap().generation();

        doc.set_transform(
            id,
            Transform2D {
                translation: Vec2::new(40.0, 15.0),
                ..Transform2D::IDENTITY
            },
        );
        assert_eq!(doc.object(id).unwrap().generation(), generation);
        let second = cache.mesh(&doc, id, 1.0).unwrap();
        assert_eq!(second, &first);
        assert_eq!(cache.build_count(), 1);

        assert!(cache.mesh(&doc, id, 2.0).is_some());
        assert_eq!(cache.build_count(), 2);
    }

    #[test]
    fn scale_changes_generation_and_rebuilds() {
        let mut doc = Document::new();
        let id = rect(&mut doc);
        let mut cache = TessellationCache::new();
        cache.mesh(&doc, id, 1.0).unwrap();
        doc.set_transform(
            id,
            Transform2D {
                scale: Vec2::new(2.0, 2.0),
                ..Transform2D::IDENTITY
            },
        );
        assert!(doc.object(id).unwrap().generation() > 1);
        cache.mesh(&doc, id, 1.0).unwrap();
        assert_eq!(cache.build_count(), 2);
        assert_eq!(cache.len(), 2);
        cache.retain_live(&doc);
        assert_eq!(cache.len(), 1);
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn a_point_edit_bumps_generation_and_rebuilds() {
        let mut doc = Document::new();
        let id = rect(&mut doc);
        let mut cache = TessellationCache::new();
        cache.mesh(&doc, id, 1.0).unwrap();
        let duckx_core::Payload::Path(mut path) = doc.object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        let mut pts = path.primary_points();
        pts[1].anchor.x += 4.0;
        path.set_contour_points(0, pts, true);
        assert!(doc.replace_payload(id, duckx_core::Payload::Path(path)));
        assert!(doc.object(id).unwrap().generation() > 1);
        cache.mesh(&doc, id, 1.0).unwrap();
        assert_eq!(cache.build_count(), 2);
        assert_eq!(cache.len(), 2);
        cache.retain_live(&doc);
        assert_eq!(cache.len(), 1);
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn an_ellipse_mesh_leaves_the_box_corner_empty() {
        let mut doc = Document::new();
        let id = doc
            .add_path(
                "oval",
                VectorPath::ellipse(20.0, 10.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let mesh = TessellationCache::new()
            .mesh(&doc, id, 1.0)
            .unwrap()
            .clone();
        assert!(
            mesh.vertices
                .iter()
                .all(|vertex| vertex[0] > 1.0 || vertex[1] > 1.0)
        );
    }

    #[test]
    fn rounded_rectangle_mesh_leaves_the_box_corner_empty() {
        let mut doc = Document::new();
        let id = doc
            .add_path(
                "rounded",
                VectorPath::rectangle(40.0, 20.0, 8.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let mut cache = TessellationCache::new();
        let mesh = cache.mesh(&doc, id, 1.0).unwrap().clone();
        assert_eq!(cache.build_count(), 1);
        assert!(
            mesh.vertices
                .iter()
                .all(|vertex| vertex[0].hypot(vertex[1]) > 1.0)
        );

        let generation = doc.object(id).unwrap().generation();
        let duckx_core::Payload::Path(mut path) = doc.object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        path.corner_radius = 12.0;
        assert!(doc.replace_payload(id, duckx_core::Payload::Path(path)));
        assert!(doc.object(id).unwrap().generation() > generation);
        cache.mesh(&doc, id, 1.0).unwrap();
        assert_eq!(cache.build_count(), 2);
        assert_eq!(cache.len(), 2);
        cache.retain_live(&doc);
        assert_eq!(cache.len(), 1);
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn path_geometry_cache_reuses_across_translate_and_prunes_stale_generations() {
        let mut doc = Document::new();
        let id = doc
            .add_path(
                "rounded",
                VectorPath::rectangle(40.0, 20.0, 6.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let mut cache = PathGeometryCache::new();
        let first = cache.resolved_geometry(&doc, id).unwrap();
        assert_eq!(cache.build_count(), 1);
        assert_eq!(cache.len(), 1);

        // Pure translation preserves generation -> cache hit.
        doc.set_transform(
            id,
            Transform2D {
                translation: Vec2::new(50.0, -15.0),
                ..Transform2D::IDENTITY
            },
        );
        let second = cache.resolved_geometry(&doc, id).unwrap();
        assert_eq!(cache.build_count(), 1);
        assert!(Arc::ptr_eq(&first, &second));

        // Scale bumps generation -> rebuilds.
        doc.set_transform(
            id,
            Transform2D {
                scale: Vec2::new(2.0, 1.0),
                ..Transform2D::IDENTITY
            },
        );
        let third = cache.resolved_geometry(&doc, id).unwrap();
        assert_eq!(cache.build_count(), 2);
        assert!(!Arc::ptr_eq(&first, &third));
        assert_eq!(cache.len(), 2);

        cache.retain_live(&doc);
        assert_eq!(cache.len(), 1);
    }

    fn point_in_tri(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
        let sign = |p1: [f32; 2], p2: [f32; 2], p3: [f32; 2]| {
            (p1[0] - p3[0]) * (p2[1] - p3[1]) - (p2[0] - p3[0]) * (p1[1] - p3[1])
        };
        let d1 = sign(p, a, b);
        let d2 = sign(p, b, c);
        let d3 = sign(p, c, a);
        let has_neg = (d1 < -1e-4) || (d2 < -1e-4) || (d3 < -1e-4);
        let has_pos = (d1 > 1e-4) || (d2 > 1e-4) || (d3 > 1e-4);
        !(has_neg && has_pos)
    }

    fn mesh_covers(mesh: &Mesh, pt: [f32; 2]) -> bool {
        mesh.indices.chunks_exact(3).any(|tri| {
            point_in_tri(
                pt,
                mesh.vertices[tri[0] as usize],
                mesh.vertices[tri[1] as usize],
                mesh.vertices[tri[2] as usize],
            )
        })
    }

    #[test]
    fn ring_tessellation_leaves_hole_center_uncovered_under_evenodd_and_opposite_nonzero() {
        use duckx_geom::{PathAnchor, Point, SubPath};
        let outer = SubPath::new(
            vec![
                PathAnchor::corner(Point::new(0.0, 0.0)),
                PathAnchor::corner(Point::new(100.0, 0.0)),
                PathAnchor::corner(Point::new(100.0, 100.0)),
                PathAnchor::corner(Point::new(0.0, 100.0)),
            ],
            true,
        );
        let hole_same = SubPath::new(
            vec![
                PathAnchor::corner(Point::new(25.0, 25.0)),
                PathAnchor::corner(Point::new(75.0, 25.0)),
                PathAnchor::corner(Point::new(75.0, 75.0)),
                PathAnchor::corner(Point::new(25.0, 75.0)),
            ],
            true,
        );
        let mut hole_opp = hole_same.clone();
        hole_opp.reverse();

        // EvenOdd leaves center uncovered regardless of winding
        let eo_mesh = tessellate_path(
            &VectorPath::from_geometry(PathData::new(
                vec![outer.clone(), hole_same.clone()],
                FillRule::EvenOdd,
            )),
            Vec2::new(1.0, 1.0),
            1.0,
        )
        .unwrap();
        assert!(!mesh_covers(&eo_mesh, [50.0, 50.0]));
        assert!(mesh_covers(&eo_mesh, [10.0, 10.0]));

        // NonZero + same winding fills center
        let nz_same_mesh = tessellate_path(
            &VectorPath::from_geometry(PathData::new(
                vec![outer.clone(), hole_same],
                FillRule::NonZero,
            )),
            Vec2::new(1.0, 1.0),
            1.0,
        )
        .unwrap();
        assert!(mesh_covers(&nz_same_mesh, [50.0, 50.0]));

        // NonZero + opposite winding leaves center uncovered
        let nz_opp_mesh = tessellate_path(
            &VectorPath::from_geometry(PathData::new(vec![outer, hole_opp], FillRule::NonZero)),
            Vec2::new(1.0, 1.0),
            1.0,
        )
        .unwrap();
        assert!(!mesh_covers(&nz_opp_mesh, [50.0, 50.0]));
        assert!(mesh_covers(&nz_opp_mesh, [10.0, 10.0]));
    }
}
