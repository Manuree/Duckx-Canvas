//! Lyon fill cache keyed by object generation and quantized zoom (ROADMAP 2.10).

use std::collections::HashMap;

use duckx_core::{Document, ObjectId, Payload};
use lyon_path::Path;
use lyon_path::Winding;
use lyon_path::builder::BorderRadii;
use lyon_path::math::{Box2D, point};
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

    /// Returns the local fill mesh for a rectangle, building it on a cache miss.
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
            let mesh = tessellate_rectangle(size.x, size.y, 0.0, zoom)?;
            self.builds += 1;
            self.meshes.insert(key, mesh);
        }
        self.meshes.get(&key)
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

fn tessellate_rectangle(width: f32, height: f32, radius: f32, zoom: f32) -> Option<Mesh> {
    let limit = width.min(height) * 0.5;
    let radius = radius.clamp(0.0, limit);
    let mut builder = Path::builder();
    builder.add_rounded_rectangle(
        &Box2D::new(point(0.0, 0.0), point(width, height)),
        &BorderRadii {
            top_left: radius,
            top_right: radius,
            bottom_left: radius,
            bottom_right: radius,
        },
        Winding::Positive,
    );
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
    }
}
