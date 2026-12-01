//! Lyon fill cache keyed by object generation and quantized zoom (ROADMAP 2.10).

use std::collections::HashMap;
use std::sync::Arc;

use duckx_core::{Document, ObjectId, PathPoint, Payload, Vec2, VectorPath};
use lyon_path::Path;
use lyon_path::math::point;
use lyon_tessellation::geometry_builder::simple_builder;
use lyon_tessellation::{FillOptions, FillTessellator, VertexBuffers};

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

/// Caches fillet-resolved local [`PathPoint`] lists per `(ObjectId, generation)`.
///
/// Vector-path frontends (such as GPUI's `PathBuilder`) reuse these points across
/// pure translations and camera pan/zoom without re-running corner fillet math.
#[derive(Debug, Default)]
pub struct PathGeometryCache {
    entries: HashMap<PathGeoKey, Arc<[PathPoint]>>,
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
    }

    /// Drops cached entries for deleted objects or superseded generations.
    pub fn retain_live(&mut self, document: &Document) {
        self.entries.retain(|key, _| {
            document
                .object(key.id)
                .is_some_and(|object| object.generation() == key.generation)
        });
    }

    /// Returns cached fillet-resolved points for `id`, computing them on a cache miss.
    pub fn resolved_points(
        &mut self,
        document: &Document,
        id: ObjectId,
    ) -> Option<Arc<[PathPoint]>> {
        let object = document.object(id)?;
        let Payload::Path(path) = document.payload(object.payload())? else {
            return None;
        };
        let key = PathGeoKey {
            id,
            generation: object.generation(),
        };
        if let Some(points) = self.entries.get(&key) {
            return Some(Arc::clone(points));
        }
        let points: Arc<[PathPoint]> =
            Arc::from(path.resolved_points(object.transform().scale).as_ref());
        self.builds += 1;
        self.entries.insert(key, Arc::clone(&points));
        Some(points)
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
    let points = path.resolved_points(scale);
    if points.len() < 2 {
        return None;
    }
    let mut builder = Path::builder();
    let start = points[0].anchor;
    builder.begin(point(start.x, start.y));
    let count = points.len();
    let segments = if path.closed { count } else { count - 1 };
    for index in 0..segments {
        let current = &points[index];
        let next = &points[(index + 1) % count];
        let to = point(next.anchor.x, next.anchor.y);
        if current.handle_out.is_none() && next.handle_in.is_none() {
            builder.line_to(to);
        } else {
            let out = current.handle_out.unwrap_or(Vec2::ZERO);
            let incoming = next.handle_in.unwrap_or(Vec2::ZERO);
            builder.cubic_bezier_to(
                point(current.anchor.x + out.x, current.anchor.y + out.y),
                point(next.anchor.x + incoming.x, next.anchor.y + incoming.y),
                to,
            );
        }
    }
    builder.end(path.closed);
    let path = builder.build();
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let mut buffers: VertexBuffers<lyon_path::math::Point, u16> = VertexBuffers::new();
    FillTessellator::new()
        .tessellate_path(
            &path,
            &FillOptions::tolerance(0.25 / zoom),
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
        path.points[1].anchor.x += 4.0;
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
        let first = cache.resolved_points(&doc, id).unwrap();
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
        let second = cache.resolved_points(&doc, id).unwrap();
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
        let third = cache.resolved_points(&doc, id).unwrap();
        assert_eq!(cache.build_count(), 2);
        assert!(!Arc::ptr_eq(&first, &third));
        assert_eq!(cache.len(), 2);

        cache.retain_live(&doc);
        assert_eq!(cache.len(), 1);
    }
}
