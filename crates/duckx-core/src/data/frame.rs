//! Grouping frame: a labeled backdrop. Membership is an explicit parent link.

use crate::ObjectId;
use crate::data::Document;
use crate::data::payload::Rgba;
use crate::math::Aabb;

const MAX_CORNER_RADIUS: f32 = 512.0;
const MAX_STROKE_WIDTH: f32 = 255.0;
const MIN_DASH_EXTENT: f32 = 1.0;
const MAX_DASH_EXTENT: f32 = 256.0;

const CONTAIN_EPSILON: f32 = 0.51;

/// Backdrop rectangle that can own other objects after a confirmed drag-in.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub width: f32,
    pub height: f32,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub corner_radius: f32,
    pub border_dashed: bool,
    pub border_dash_length: f32,
    pub border_dash_gap: f32,
}

impl Frame {
    pub const DEFAULT_WIDTH: f32 = 360.0;
    pub const DEFAULT_HEIGHT: f32 = 240.0;
    pub const MIN_EXTENT: f32 = 32.0;
    /// Legacy canvas-grid fill (`#d8d8dc`) at 72% opacity.
    pub const DEFAULT_FILL: Rgba = Rgba::new(216.0 / 255.0, 216.0 / 255.0, 220.0 / 255.0, 0.72);
    /// Legacy accent stroke (`#f7995e`).
    pub const DEFAULT_STROKE: Rgba = Rgba::new(247.0 / 255.0, 153.0 / 255.0, 94.0 / 255.0, 0.85);
    pub const DEFAULT_STROKE_WIDTH: f32 = 2.0;
    pub const DEFAULT_CORNER_RADIUS: f32 = 8.0;

    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width: width.max(Self::MIN_EXTENT),
            height: height.max(Self::MIN_EXTENT),
            fill: Self::DEFAULT_FILL,
            stroke: Self::DEFAULT_STROKE,
            stroke_width: Self::DEFAULT_STROKE_WIDTH,
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            border_dashed: false,
            border_dash_length: 8.0,
            border_dash_gap: 4.0,
        }
    }

    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        self.width = width.max(Self::MIN_EXTENT);
        self.height = height.max(Self::MIN_EXTENT);
    }

    pub fn scale_metrics(&mut self, factor: f32) {
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, MAX_CORNER_RADIUS);
        self.stroke_width = (self.stroke_width * factor).clamp(0.0, MAX_STROKE_WIDTH);
        if self.border_dashed {
            self.border_dash_length =
                (self.border_dash_length * factor).clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT);
            self.border_dash_gap =
                (self.border_dash_gap * factor).clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT);
        }
    }
}

pub fn is_frame(document: &Document, id: ObjectId) -> bool {
    matches!(
        document.object_payload(id),
        Some(crate::data::Payload::Frame(_))
    )
}

/// Selected frames plus the objects already parented to them, in the given order.
pub fn expand_frame_members(document: &Document, ids: &[ObjectId]) -> Vec<ObjectId> {
    let mut out = ids.to_vec();
    let mut index = 0;
    while index < out.len() {
        let id = out[index];
        if is_frame(document, id) {
            for child in document.children(id) {
                if !out.contains(&child) && !is_frame(document, child) {
                    out.push(child);
                }
            }
        }
        index += 1;
    }
    out
}

/// Frames whose axis-aligned bounds fully contain `id`, front-most first.
///
/// Frames never contain other frames. Overlap that does not cover the whole
/// object is ignored.
pub fn frames_fully_containing(document: &Document, id: ObjectId) -> Vec<ObjectId> {
    if is_frame(document, id) {
        return Vec::new();
    }
    let Some(inner) = document.world_aabb(id) else {
        return Vec::new();
    };
    let mut frames: Vec<(i32, ObjectId)> = document
        .stack_order()
        .into_iter()
        .filter(|frame_id| *frame_id != id && is_frame(document, *frame_id))
        .filter_map(|frame_id| {
            let outer = document.world_aabb(frame_id)?;
            aabb_contains(outer, inner).then(|| {
                let z = document
                    .object(frame_id)
                    .map(|object| object.z_index())
                    .unwrap_or(0);
                (z, frame_id)
            })
        })
        .collect();
    frames.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.index().cmp(&a.1.index())));
    frames.into_iter().map(|(_, id)| id).collect()
}

fn aabb_contains(outer: Aabb, inner: Aabb) -> bool {
    inner.min.x >= outer.min.x - CONTAIN_EPSILON
        && inner.min.y >= outer.min.y - CONTAIN_EPSILON
        && inner.max.x <= outer.max.x + CONTAIN_EPSILON
        && inner.max.y <= outer.max.y + CONTAIN_EPSILON
}
