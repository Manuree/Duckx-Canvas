//! Document: objects, payloads, and the asset store (ROADMAP 2.2).

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::data::asset::AssetStore;
use crate::data::group::{group_members, is_group};
use crate::data::nodes::Connection;
use crate::data::object::Object;
use crate::data::payload::{Draw, Image, Line, Payload, Text, VectorPath};
use crate::data::spatial::SpatialIndex;
use crate::data::state::ObjectState;
use crate::data::{
    AsciiArtboard, Bookmark, CodeBlock, ColorPalette, ComicGrid, Frame, Markdown, NodeKind,
    NodePayload, ScheduledTasks, TodoList,
};
use crate::id::Arena;
use crate::math::{Aabb, Transform2D, Vec2};
use crate::{AssetId, ConnectionId, ObjectId, PayloadId};

/// Longest pixel edge produced by canvas rasterization, including the Rasterize node.
pub const MAX_RASTER_EDGE: u32 = 4096;

/// Pixel size for `pixels_per_unit` over `bounds`.
///
/// `scale = pixels_per_unit.min(MAX_RASTER_EDGE / longest_side)`, then each axis
/// is rounded and clamped to `1..=MAX_RASTER_EDGE`. The long side and the short
/// side share that reduced scale.
pub fn raster_pixel_size(bounds: Aabb, pixels_per_unit: f32) -> (u32, u32) {
    let width = bounds.width().abs();
    let height = bounds.height().abs();
    let longest = width.max(height).max(1.0);
    let ppu = if pixels_per_unit.is_finite() && pixels_per_unit > 0.0 {
        pixels_per_unit
    } else {
        1.0
    };
    let long_px = (longest * ppu).min(MAX_RASTER_EDGE as f32).max(1.0);
    let scale = long_px / longest;
    let axis = |span: f32| (span * scale).round().clamp(1.0, MAX_RASTER_EDGE as f32) as u32;
    (axis(width), axis(height))
}

fn ensure_raster_extent(mut aabb: Aabb, min_extent: f32) -> Aabb {
    if !aabb.width().is_finite() || aabb.width() < min_extent {
        let cx = if aabb.min.x.is_finite() && aabb.max.x.is_finite() {
            (aabb.min.x + aabb.max.x) * 0.5
        } else {
            0.0
        };
        aabb.min.x = cx - min_extent * 0.5;
        aabb.max.x = cx + min_extent * 0.5;
    }
    if !aabb.height().is_finite() || aabb.height() < min_extent {
        let cy = if aabb.min.y.is_finite() && aabb.max.y.is_finite() {
            (aabb.min.y + aabb.max.y) * 0.5
        } else {
            0.0
        };
        aabb.min.y = cy - min_extent * 0.5;
        aabb.max.y = cy + min_extent * 0.5;
    }
    aabb
}

/// Failure while editing a [`Document`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentError {
    /// `parent` is not a live object.
    MissingParent(ObjectId),
    /// `parent` cannot accept this child (for example a Flow with cross-boundary targets).
    InvalidParent(ObjectId),
    /// The object id is stale or was never inserted.
    MissingObject(ObjectId),
    /// Parenting would create a cycle.
    ParentCycle(ObjectId),
    /// The socket is not declared on that object kind in that direction.
    UnknownSocket,
    /// Output and input socket types differ.
    IncompatibleSockets,
    /// The input already has its one allowed connection.
    InputOccupied,
    /// The wire would cycle back to its source.
    ConnectionCycle,
    /// A package tried to reuse a live connection id.
    DuplicateConnection,
    /// A path needs at least two points.
    InvalidPath,
    /// A draw layer needs at least one non-empty stroke.
    InvalidDraw,
    /// The image input is fed by a connection, so the stored asset stays put.
    Driven(ObjectId),
    /// The object is not an image.
    NotImage(ObjectId),
    /// `set_image_asset` was given an id the asset store does not hold.
    MissingAsset,
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocumentError::MissingParent(id) => write!(f, "missing parent {id:?}"),
            DocumentError::InvalidParent(id) => {
                write!(f, "parent {id:?} cannot accept this child")
            }
            DocumentError::MissingObject(id) => write!(f, "missing object {id:?}"),
            DocumentError::ParentCycle(id) => write!(f, "parent cycle at {id:?}"),
            DocumentError::UnknownSocket => write!(f, "unknown socket"),
            DocumentError::IncompatibleSockets => write!(f, "incompatible sockets"),
            DocumentError::InputOccupied => write!(f, "input already connected"),
            DocumentError::ConnectionCycle => write!(f, "connection cycle"),
            DocumentError::InvalidPath => write!(f, "path needs at least two points"),
            DocumentError::InvalidDraw => write!(f, "draw needs at least one stroke with points"),
            DocumentError::DuplicateConnection => write!(f, "duplicate connection id"),
            DocumentError::Driven(id) => write!(f, "driven image {id:?}"),
            DocumentError::NotImage(id) => write!(f, "not an image {id:?}"),
            DocumentError::MissingAsset => write!(f, "missing asset"),
        }
    }
}

impl std::error::Error for DocumentError {}

/// Headless canvas document.
#[derive(Debug, Default)]
pub struct Document {
    pub(in crate::data) objects: Arena<ObjectId, Object>,
    pub(in crate::data) payloads: Arena<PayloadId, Payload>,
    pub(in crate::data) assets: AssetStore,
    index: SpatialIndex,
    key_index: HashMap<String, ObjectId>,
    next_z: i32,
    pub(in crate::data) connections: Arena<ConnectionId, Connection>,
    meta: BTreeMap<String, serde_json::Value>,
    extra_archive_entries: BTreeMap<String, Arc<[u8]>>,
    recovery_entries: BTreeMap<String, Arc<[u8]>>,
    pinned_assets: HashMap<AssetId, String>,
    missing_asset_names: HashMap<ObjectId, String>,
    missing_asset_aliases: HashMap<AssetId, String>,
    output_previews: HashMap<ObjectId, AssetId>,
    output_preview_generation: u64,
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn object_count(&self) -> usize {
        self.objects.len()
    }

    pub fn object(&self, id: ObjectId) -> Option<&Object> {
        self.objects.get(id)
    }

    /// Looks up a live object in O(1) by its persistent [`Object::key`].
    pub fn object_by_key(&self, key: &str) -> Option<ObjectId> {
        self.key_index.get(key).copied()
    }

    /// Returns all live objects whose name matches `name` exactly, in stack order.
    pub fn objects_by_name(&self, name: &str) -> Vec<ObjectId> {
        self.stack_order()
            .into_iter()
            .filter(|&id| self.objects.get(id).is_some_and(|o| o.name() == name))
            .collect()
    }

    /// Document-level extension/plugin metadata (namespaced by caller).
    pub fn meta(&self) -> &BTreeMap<String, serde_json::Value> {
        &self.meta
    }

    pub fn meta_get(&self, key: &str) -> Option<&serde_json::Value> {
        self.meta.get(key)
    }

    /// Sets or removes document-level metadata directly (non-history).
    /// Undoable UI/plugin scripts should prefer [`crate::SetDocumentMeta`] via `Session::exec`.
    pub fn set_meta(&mut self, key: impl Into<String>, value: Option<serde_json::Value>) -> bool {
        let key = key.into();
        match value {
            Some(v) => {
                if self.meta.get(&key) == Some(&v) {
                    return false;
                }
                self.meta.insert(key, v);
                true
            }
            None => self.meta.remove(&key).is_some(),
        }
    }

    /// Non-core archive entries (e.g., `extensions/...`, `plugins/...`) preserved across `.duckx` v2 save/load.
    pub fn extra_archive_entries(&self) -> &BTreeMap<String, Arc<[u8]>> {
        &self.extra_archive_entries
    }

    /// Stores or deletes a non-core archive entry for `.duckx` v2 persistence.
    pub fn set_extra_archive_entry(
        &mut self,
        path: impl Into<String>,
        bytes: Option<Arc<[u8]>>,
    ) -> bool {
        let path = path.into();
        match bytes {
            Some(data) => {
                self.extra_archive_entries.insert(path, data);
                true
            }
            None => self.extra_archive_entries.remove(&path).is_some(),
        }
    }

    /// Raw damaged package data preserved under `recovery/` until the next save.
    pub fn recovery_entries(&self) -> &BTreeMap<String, Arc<[u8]>> {
        &self.recovery_entries
    }

    pub fn set_recovery_entry(&mut self, path: impl Into<String>, bytes: Option<Arc<[u8]>>) -> bool {
        let path = path.into();
        match bytes {
            Some(data) => {
                self.recovery_entries.insert(path, data);
                true
            }
            None => self.recovery_entries.remove(&path).is_some(),
        }
    }

    /// Assets kept in the package even when no object currently references them.
    pub fn pinned_assets(&self) -> &HashMap<AssetId, String> {
        &self.pinned_assets
    }

    pub fn pin_asset(&mut self, id: AssetId, original_name: impl Into<String>) {
        if self.assets.get(id).is_none() {
            return;
        }
        if !self.pinned_assets.contains_key(&id) {
            let _ = self.assets.retain(id);
        }
        self.pinned_assets.insert(id, original_name.into());
    }

    pub fn unpin_asset(&mut self, id: AssetId) {
        if self.pinned_assets.remove(&id).is_some() {
            self.assets.release(id);
        }
    }

    pub fn missing_asset_name(&self, id: ObjectId) -> Option<&str> {
        self.missing_asset_names.get(&id).map(String::as_str)
    }

    pub fn set_missing_asset_name(&mut self, id: ObjectId, name: Option<String>) {
        match name {
            Some(name) if !name.is_empty() => {
                self.missing_asset_names.insert(id, name);
            }
            _ => {
                self.missing_asset_names.remove(&id);
            }
        }
    }

    pub fn missing_asset_names(&self) -> &HashMap<ObjectId, String> {
        &self.missing_asset_names
    }

    pub fn missing_asset_alias(&self, id: AssetId) -> Option<&str> {
        self.missing_asset_aliases.get(&id).map(String::as_str)
    }

    pub fn set_missing_asset_alias(&mut self, id: AssetId, name: impl Into<String>) {
        let name = name.into();
        if !name.is_empty() {
            self.missing_asset_aliases.insert(id, name);
        }
    }

    pub(crate) fn set_object_meta(
        &mut self,
        id: ObjectId,
        key: String,
        value: Option<serde_json::Value>,
    ) -> bool {
        self.objects
            .get_mut(id)
            .is_some_and(|obj| obj.set_meta(key, value))
    }

    pub fn iter_objects(&self) -> impl Iterator<Item = (ObjectId, &Object)> {
        self.objects.iter()
    }

    pub(crate) fn assets(&self) -> &AssetStore {
        &self.assets
    }

    pub(crate) fn stage_asset(&mut self, bytes: &[u8]) -> AssetId {
        self.assets.stage(bytes)
    }

    /// Inserts an object loaded from a package at its saved ids.
    pub(crate) fn insert_loaded(&mut self, id: ObjectId, state: ObjectState) -> bool {
        let payload = state.payload;
        let payload_id = state.payload_id;
        if !self.retain_payload_checked(&payload) {
            return false;
        }
        if !self.payloads.insert_at(payload_id, payload.clone()) {
            self.release_payload(&payload);
            return false;
        }
        let mut object = Object::new(
            state.name,
            state.parent,
            state.transform,
            state.z_index,
            payload_id,
        )
        .with_key(state.key)
        .with_meta(state.meta)
        .with_original_name(state.original_name);
        object.set_generation(state.generation);
        let obj_key = object.key().to_string();
        if !self.objects.insert_at(id, object) {
            self.payloads.remove(payload_id);
            self.release_payload(&payload);
            return false;
        }
        self.key_index.insert(obj_key, id);
        if state.z_index >= self.next_z {
            self.next_z = state.z_index.saturating_add(1);
        }
        self.index_object(id);
        true
    }

    pub(crate) fn insert_loaded_payload_record(&mut self, payload: Payload) -> PayloadId {
        self.payloads.insert(payload)
    }

    pub(crate) fn insert_loaded_object_record(
        &mut self,
        name: String,
        parent: Option<ObjectId>,
        transform: Transform2D,
        z_index: i32,
        payload_id: PayloadId,
        key: String,
    ) -> ObjectId {
        let object = Object::new(name, parent, transform, z_index, payload_id).with_key(key);
        let obj_key = object.key().to_string();
        let id = self.objects.insert(object);
        self.key_index.insert(obj_key, id);
        if z_index >= self.next_z {
            self.next_z = z_index.saturating_add(1);
        }
        self.index_object(id);
        id
    }

    pub fn payload(&self, id: PayloadId) -> Option<Payload> {
        self.payloads.get(id).cloned()
    }

    pub fn payload_ref(&self, id: PayloadId) -> Option<&Payload> {
        self.payloads.get(id)
    }

    pub fn object_payload(&self, id: ObjectId) -> Option<Payload> {
        let object = self.objects.get(id)?;
        self.payloads.get(object.payload()).cloned()
    }

    pub fn object_payload_ref(&self, id: ObjectId) -> Option<&Payload> {
        let object = self.objects.get(id)?;
        self.payloads.get(object.payload())
    }

    pub fn world_aabb(&self, id: ObjectId) -> Option<Aabb> {
        let object = self.objects.get(id)?;
        let payload = self.payloads.get(object.payload())?;
        if let Payload::Flow(flow) = payload {
            return self.flow_world_aabb(flow, object.transform().translation);
        }
        Some(object.transform().world_aabb(payload.size()))
    }

    /// Exact world-space curve bounding box (`ParamCurveExtrema`) for path objects,
    /// falling back to [`Self::world_aabb`] for box-based payloads.
    pub fn object_tight_aabb(&self, id: ObjectId) -> Option<Aabb> {
        use duckx_geom::Shape as _;
        let object = self.objects.get(id)?;
        let payload = self.payloads.get(object.payload())?;
        let transform = object.transform();
        match payload {
            Payload::Path(path) => {
                let mut bez = path.resolved_geometry(transform.scale).to_bezpath();
                bez.apply_affine(transform.to_affine(path.size()));
                let r = bez.bounding_box();
                Some(Aabb {
                    min: Vec2::new(r.x0 as f32, r.y0 as f32),
                    max: Vec2::new(r.x1 as f32, r.y1 as f32),
                })
            }
            Payload::Group(_) => crate::data::group_tight_aabb(self, id),
            Payload::Flow(flow) => self.flow_world_aabb(flow, transform.translation),
            _ => Some(transform.world_aabb(payload.size())),
        }
    }

    /// World rectangle used by the Rasterize node for both pixel size and drawing.
    ///
    /// Starts from [`Self::object_tight_aabb`]. A group is the union of its members'
    /// raster bounds. A visible path stroke expands the box by half the stroke plus
    /// one world unit, matching the rasterizer, so the bitmap is not clipped.
    /// The box is at least 1×1 world units.
    pub fn object_raster_bounds(&self, id: ObjectId) -> Option<Aabb> {
        let aabb = if is_group(self, id) {
            let members = group_members(self, id);
            if members.is_empty() {
                self.object_tight_aabb(id)?
            } else {
                let mut union: Option<Aabb> = None;
                for member in members {
                    let Some(member_bounds) = self.object_raster_bounds(member) else {
                        continue;
                    };
                    union = Some(match union {
                        Some(acc) => Aabb {
                            min: Vec2::new(
                                acc.min.x.min(member_bounds.min.x),
                                acc.min.y.min(member_bounds.min.y),
                            ),
                            max: Vec2::new(
                                acc.max.x.max(member_bounds.max.x),
                                acc.max.y.max(member_bounds.max.y),
                            ),
                        },
                        None => member_bounds,
                    });
                }
                union.or_else(|| self.object_tight_aabb(id))?
            }
        } else {
            let mut aabb = self.object_tight_aabb(id)?;
            if let Some(Payload::Path(path)) = self.object_payload_ref(id)
                && path.stroke_width > 0.0
                && path.stroke.is_visible()
            {
                let pad = path.stroke_outward_pad() + 1.0;
                aabb = Aabb {
                    min: Vec2::new(aabb.min.x - pad, aabb.min.y - pad),
                    max: Vec2::new(aabb.max.x + pad, aabb.max.y + pad),
                };
                if path.stroke_align == duckx_geom::StrokeAlign::Outer
                    && let Some(object) = self.object(id)
                    && let Some(stroke_geom) =
                        path.resolved_stroke_geometry(object.transform().scale)
                    && stroke_geom.is_valid()
                {
                    use duckx_geom::Shape as _;
                    let transform = object.transform();
                    let mut bez = stroke_geom.to_bezpath();
                    bez.apply_affine(transform.to_affine(path.size()));
                    let r = bez.bounding_box();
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
            }
            aabb
        };
        Some(ensure_raster_extent(aabb, 1.0))
    }

    /// Changes when a Rasterize source's pixels would change.
    ///
    /// Content generation covers text, path, and style edits. A group includes
    /// every member in paint order, plus each member's translation, so a child
    /// edit or a shuffle inside the group invalidates it. The root object's
    /// own translation is left out because the bitmap is cropped to its bounds.
    pub fn raster_source_stamp(&self, id: ObjectId) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.hash_raster_source(id, &mut hasher, false);
        hasher.finish()
    }

    fn hash_raster_source(&self, id: ObjectId, hasher: &mut impl Hasher, hash_translation: bool) {
        let Some(object) = self.object(id) else {
            return;
        };
        object.generation().hash(hasher);
        let transform = object.transform();
        transform.scale.x.to_bits().hash(hasher);
        transform.scale.y.to_bits().hash(hasher);
        transform.rotation.to_bits().hash(hasher);
        if hash_translation {
            transform.translation.x.to_bits().hash(hasher);
            transform.translation.y.to_bits().hash(hasher);
        }
        if !is_group(self, id) {
            return;
        }
        let members = group_members(self, id);
        members.len().hash(hasher);
        for member in members {
            self.hash_raster_source(member, hasher, true);
        }
    }

    /// Objects whose world bounds meet `bounds`, ordered back-to-front.
    pub fn query_viewport(&self, bounds: Aabb) -> Vec<ObjectId> {
        let mut ids = self.index.query(bounds);
        let flows: Vec<ObjectId> = self
            .flow_ids()
            .into_iter()
            .filter(|&id| {
                self.world_aabb(id)
                    .is_some_and(|aabb| aabb.intersects(bounds))
            })
            .collect();
        if flows.is_empty() {
            return ids;
        }
        ids.extend(flows);
        ids.sort_by_key(|id| {
            (
                self.objects.get(*id).map_or(i32::MIN, |o| o.z_index()),
                id.index(),
                id.generation(),
            )
        });
        ids
    }

    /// Front-most object whose geometry (or bounds for non-vector objects) contains `point`.
    ///
    /// Path objects perform exact compound-path fill/stroke hit-testing so clicks inside holes
    /// pass through to objects behind them. A frame is chosen only when no other object matches.
    pub fn hit_test(&self, point: Vec2) -> Option<ObjectId> {
        self.hit_test_in_scope(point, None)
    }

    /// Scoped variant of [`Self::hit_test`]: when `scope` is `Some(group_id)`, only descendants
    /// of `group_id` can hit and the result promotes to a direct child of `group_id`.
    pub fn hit_test_in_scope(&self, point: Vec2, scope: Option<ObjectId>) -> Option<ObjectId> {
        let hits: Vec<ObjectId> = self
            .index
            .hits_at(point)
            .into_iter()
            .filter(|id| {
                crate::data::shown_on_canvas(self, *id, scope)
                    && crate::data::resolve_in_scope(self, *id, scope).is_some()
                    && self.object_hits_point(*id, point)
            })
            .collect();
        let flow_hit = || {
            self.flow_ids().into_iter().rev().find(|&id| {
                crate::data::shown_on_canvas(self, id, scope)
                    && crate::data::resolve_in_scope(self, id, scope).is_some()
                    && self.flow_hits_point(id, point)
            })
        };
        let leaf = flow_hit()
            .or_else(|| {
                hits.iter()
                    .copied()
                    .find(|id| !crate::data::is_frame(self, *id) && !crate::data::is_group(self, *id))
            })
            .or_else(|| {
                hits.iter()
                    .copied()
                    .find(|id| !crate::data::is_frame(self, *id))
            })
            .or_else(|| hits.first().copied())?;
        crate::data::resolve_in_scope(self, leaf, scope)
    }

    /// Hit-tests only non-Flow targets inside `scope` so dragging a Flow end onto
    /// an object is never blocked by an existing Flow curve painted on top.
    pub fn hit_test_flow_target_in_scope(
        &self,
        point: Vec2,
        scope: Option<ObjectId>,
    ) -> Option<ObjectId> {
        let hits: Vec<ObjectId> = self
            .index
            .hits_at(point)
            .into_iter()
            .filter(|id| {
                crate::data::shown_on_canvas(self, *id, scope)
                    && crate::data::resolve_in_scope(self, *id, scope).is_some()
                    && self.object_hits_point(*id, point)
            })
            .collect();
        let leaf = hits
            .iter()
            .copied()
            .find(|id| !crate::data::is_frame(self, *id) && !crate::data::is_group(self, *id))
            .or_else(|| {
                hits.iter()
                    .copied()
                    .find(|id| !crate::data::is_frame(self, *id))
            })
            .or_else(|| hits.first().copied())?;
        crate::data::resolve_in_scope(self, leaf, scope).filter(|id| self.is_flow_target(*id))
    }

    fn object_hits_point(&self, id: ObjectId, point: Vec2) -> bool {
        let Some(object) = self.objects.get(id) else {
            return false;
        };
        let Some(payload) = self.payloads.get(object.payload()) else {
            return false;
        };
        if matches!(payload, Payload::Group(_)) {
            // Invisible: select only via children, then promote in hit_test.
            return false;
        }
        // Clip Group content (not the mask itself) only hits inside the mask silhouette
        // so empty clipped regions pass through to objects behind.
        if let Some(parent) = object.parent()
            && crate::data::is_clip_group(self, parent)
            && crate::data::clip_mask_id(self, parent) != Some(id)
            && !self.clip_mask_contains_point(parent, point)
        {
            return false;
        }
        match payload {
            Payload::Path(path) => self.path_hits_point(object.transform(), path, point),
            _ => true,
        }
    }

    /// Whether `point` lies in the filled silhouette of a Clip Group's mask path.
    fn clip_mask_contains_point(&self, group_id: ObjectId, point: Vec2) -> bool {
        let Some(mask_id) = crate::data::clip_mask_id(self, group_id) else {
            return false;
        };
        let Some(object) = self.object(mask_id) else {
            return false;
        };
        let Some(Payload::Path(path)) = self.object_payload(mask_id) else {
            return false;
        };
        let transform = object.transform();
        let mut world_bez = path.resolved_geometry(transform.scale).to_bezpath();
        world_bez.apply_affine(transform.to_affine(path.size()));
        let pt = duckx_geom::Point::new(f64::from(point.x), f64::from(point.y));
        duckx_geom::hit::fill_contains(&world_bez, path.fill_rule(), pt)
    }

    fn path_hits_point(&self, transform: Transform2D, path: &VectorPath, point: Vec2) -> bool {
        let mut world_bez = path.resolved_geometry(transform.scale).to_bezpath();
        world_bez.apply_affine(transform.to_affine(path.size()));
        let pt = duckx_geom::Point::new(f64::from(point.x), f64::from(point.y));
        let has_fill = path.has_visible_fill();
        let has_stroke = path.stroke_width > 0.001 && path.stroke.is_visible();
        if has_fill && duckx_geom::hit::fill_contains(&world_bez, path.fill_rule(), pt) {
            return true;
        }
        if has_stroke {
            let stroke_w = f64::from(path.stroke_width);
            if path.stroke_align == duckx_geom::StrokeAlign::Center || !path.has_closed_contours() {
                if duckx_geom::hit::stroke_contains(&world_bez, stroke_w, 2.0, pt) {
                    return true;
                }
            } else if path.all_contours_closed() {
                if duckx_geom::hit::stroke_contains_aligned(
                    &world_bez,
                    path.fill_rule(),
                    stroke_w,
                    path.stroke_align,
                    2.0,
                    pt,
                ) {
                    return true;
                }
            } else {
                let resolved = path.resolved_geometry(transform.scale);
                let affine = transform.to_affine(path.size());
                let (closed_subs, open_subs): (Vec<_>, Vec<_>) =
                    resolved.subpaths.iter().cloned().partition(|sp| sp.closed);
                if !closed_subs.is_empty() {
                    let mut closed_bez =
                        duckx_geom::PathData::new(closed_subs, path.fill_rule()).to_bezpath();
                    closed_bez.apply_affine(affine);
                    if duckx_geom::hit::stroke_contains_aligned(
                        &closed_bez,
                        path.fill_rule(),
                        stroke_w,
                        path.stroke_align,
                        2.0,
                        pt,
                    ) {
                        return true;
                    }
                }
                if !open_subs.is_empty() {
                    let mut open_bez =
                        duckx_geom::PathData::new(open_subs, path.fill_rule()).to_bezpath();
                    open_bez.apply_affine(affine);
                    if duckx_geom::hit::stroke_contains(&open_bez, stroke_w, 2.0, pt) {
                        return true;
                    }
                }
            }
        }
        !has_fill && !has_stroke && duckx_geom::hit::stroke_contains(&world_bez, 0.0, 2.0, pt)
    }

    pub fn asset_bytes(&self, id: AssetId) -> Option<Arc<[u8]>> {
        self.assets.get(id)
    }

    pub fn asset_refs(&self, id: AssetId) -> usize {
        self.assets.ref_count(id)
    }

    pub fn asset_count(&self) -> usize {
        self.assets.len()
    }

    pub fn add_path(
        &mut self,
        name: impl Into<String>,
        path: VectorPath,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        if !path.is_valid() {
            return Err(DocumentError::InvalidPath);
        }
        self.insert_object(name.into(), Payload::Path(path), transform, parent)
    }

    /// Stores `bytes` in the asset store and creates an image object.
    ///
    /// `width` and `height` are the local layout size. Decoding those from the
    /// bytes is a later render slice.
    pub fn add_image(
        &mut self,
        name: impl Into<String>,
        width: f32,
        height: f32,
        bytes: &[u8],
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.require_parent(parent)?;
        let asset = self.assets.insert(bytes);
        let payload = Payload::Image(Image {
            asset,
            width,
            height,
            pip_state: None,
            url: None,
            opacity: 1.0,
        });
        match self.insert_object(name.into(), payload, transform, parent) {
            Ok(id) => {
                if let Some(object) = self.object(id) {
                    let original = object.name().to_string();
                    let _ = self.set_original_name(id, original);
                }
                Ok(id)
            }
            Err(err) => {
                self.assets.release(asset);
                Err(err)
            }
        }
    }

    /// Stores raw multi-frame animation `bytes` in the asset store and creates an
    /// [`crate::AnimatedImage`] object.
    pub fn add_animated_image(
        &mut self,
        name: impl Into<String>,
        width: f32,
        height: f32,
        bytes: &[u8],
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.require_parent(parent)?;
        let asset = self.assets.insert(bytes);
        let payload = Payload::AnimatedImage(crate::AnimatedImage {
            asset,
            width,
            height,
            url: None,
            opacity: 1.0,
            playing: true,
            current_frame: 0,
        });
        match self.insert_object(name.into(), payload, transform, parent) {
            Ok(id) => {
                if let Some(object) = self.object(id) {
                    let original = object.name().to_string();
                    let _ = self.set_original_name(id, original);
                }
                Ok(id)
            }
            Err(err) => {
                self.assets.release(asset);
                Err(err)
            }
        }
    }

    /// Stores `bytes` in the asset store and creates an embedded SVG object.
    #[allow(clippy::too_many_arguments)]
    pub fn add_svg(
        &mut self,
        name: impl Into<String>,
        width: f32,
        height: f32,
        color: crate::Rgba,
        preserve_colors: bool,
        bytes: &[u8],
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.require_parent(parent)?;
        let asset = self.assets.insert(bytes);
        let payload = Payload::Svg(crate::Svg {
            asset,
            width,
            height,
            color,
            preserve_colors,
            url: None,
        });
        match self.insert_object(name.into(), payload, transform, parent) {
            Ok(id) => {
                if let Some(object) = self.object(id) {
                    let original = object.name().to_string();
                    let _ = self.set_original_name(id, original);
                }
                Ok(id)
            }
            Err(err) => {
                self.assets.release(asset);
                Err(err)
            }
        }
    }

    /// Inserts a text box. The string lives in the payload's [`Arc`](std::sync::Arc).
    pub fn add_text(
        &mut self,
        name: impl Into<String>,
        text: Text,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(name.into(), Payload::Text(text), transform, parent)
    }

    /// Inserts a code block card.
    pub fn add_code_block(
        &mut self,
        name: impl Into<String>,
        code_block: CodeBlock,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(
            name.into(),
            Payload::CodeBlock(code_block),
            transform,
            parent,
        )
    }

    /// Inserts a Markdown document card.
    pub fn add_markdown(
        &mut self,
        name: impl Into<String>,
        markdown: Markdown,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(name.into(), Payload::Markdown(markdown), transform, parent)
    }

    /// Inserts a Bookmark card.
    pub fn add_bookmark(
        &mut self,
        name: impl Into<String>,
        bookmark: Bookmark,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(name.into(), Payload::Bookmark(bookmark), transform, parent)
    }

    /// Inserts a Color Palette card.
    pub fn add_color_palette(
        &mut self,
        name: impl Into<String>,
        mut palette: ColorPalette,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        palette.recompute_size();
        self.insert_object(
            name.into(),
            Payload::ColorPalette(palette),
            transform,
            parent,
        )
    }

    /// Inserts a Python add-on `duckx.Object` canvas object.
    pub fn add_plugin_object(
        &mut self,
        name: impl Into<String>,
        plugin_object: crate::data::PluginObject,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(
            name.into(),
            Payload::PluginObject(plugin_object),
            transform,
            parent,
        )
    }

    /// Replaces the cached rendered asset on a [`PluginObject`] without creating an undo entry.
    pub(crate) fn replace_plugin_object_cache(
        &mut self,
        id: ObjectId,
        bytes: &[u8],
        format: String,
    ) -> Option<AssetId> {
        let Some(Payload::PluginObject(mut obj)) = self.object_payload(id) else {
            return None;
        };
        let old = obj.cached_asset.take();
        let next = self.assets.insert(bytes);
        obj.cached_asset = Some(next);
        obj.cached_format = format;
        if let Some(old_id) = old
            && old_id != next
        {
            self.assets.release(old_id);
        }
        self.replace_payload(id, Payload::PluginObject(obj));
        Some(next)
    }

    /// Inserts a grouping frame. Membership stays empty until an explicit parent edit.
    pub fn add_frame(
        &mut self,
        name: impl Into<String>,
        frame: Frame,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(name.into(), Payload::Frame(frame), transform, parent)
    }

    /// Inserts an invisible multi-object group.
    pub fn add_group(
        &mut self,
        name: impl Into<String>,
        group: crate::data::Group,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(name.into(), Payload::Group(group), transform, parent)
    }

    /// Inserts a Todo List card.
    pub fn add_todo_list(
        &mut self,
        name: impl Into<String>,
        todo_list: TodoList,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(name.into(), Payload::TodoList(todo_list), transform, parent)
    }

    /// Inserts a Scheduled Tasks card.
    pub fn add_scheduled_tasks(
        &mut self,
        name: impl Into<String>,
        scheduled_tasks: ScheduledTasks,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(
            name.into(),
            Payload::ScheduledTasks(scheduled_tasks),
            transform,
            parent,
        )
    }

    /// Inserts a Copy Files card.
    pub fn add_copy_files(
        &mut self,
        name: impl Into<String>,
        copy_files: crate::data::CopyFiles,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(
            name.into(),
            Payload::CopyFiles(copy_files),
            transform,
            parent,
        )
    }

    /// Inserts an Ascii Artboard card.
    pub fn add_ascii_artboard(
        &mut self,
        name: impl Into<String>,
        ascii_artboard: AsciiArtboard,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(
            name.into(),
            Payload::AsciiArtboard(ascii_artboard),
            transform,
            parent,
        )
    }

    /// Inserts a Comic Grid object, retaining any panel image assets already in the store.
    pub fn add_comic_grid(
        &mut self,
        name: impl Into<String>,
        comic_grid: ComicGrid,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        let payload = Payload::ComicGrid(comic_grid);
        if !self.retain_payload_checked(&payload) {
            return Err(DocumentError::MissingAsset);
        }
        match self.insert_object(name.into(), payload.clone(), transform, parent) {
            Ok(id) => Ok(id),
            Err(err) => {
                self.release_payload(&payload);
                Err(err)
            }
        }
    }

    /// Inserts a cloned object with a pre-built [`Payload`], retaining any referenced assets.
    pub(crate) fn insert_cloned_with_payload(
        &mut self,
        name: String,
        payload: Payload,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        if let Payload::Path(path) = &payload
            && !path.is_valid()
        {
            return Err(DocumentError::InvalidPath);
        }
        if let Payload::Draw(draw) = &payload
            && (draw.strokes.is_empty() || draw.strokes.iter().any(|s| s.points.is_empty()))
        {
            return Err(DocumentError::InvalidDraw);
        }
        self.require_parent(parent)?;
        if !self.retain_payload_checked(&payload) {
            return Err(DocumentError::MissingAsset);
        }
        match self.insert_object(name, payload.clone(), transform, parent) {
            Ok(id) => Ok(id),
            Err(err) => {
                self.release_payload(&payload);
                Err(err)
            }
        }
    }

    /// Inserts raw bytes into the deduplicated asset store and returns its [`AssetId`].
    pub(crate) fn insert_asset_bytes(&mut self, bytes: &[u8]) -> AssetId {
        self.assets.insert(bytes)
    }

    /// Releases one reference to `asset` in the asset store.
    pub(crate) fn release_asset(&mut self, asset: AssetId) {
        self.assets.release(asset);
    }

    /// Like [`Self::insert_cloned_with_payload`] but keeps `key` so frame sync
    /// can match the object against its counterpart in another document.
    pub(crate) fn insert_cloned_with_payload_keyed(
        &mut self,
        name: String,
        key: String,
        payload: Payload,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        let id = self.insert_cloned_with_payload(name, payload, transform, parent)?;
        if !key.is_empty()
            && let Some(object) = self.objects.get_mut(id)
        {
            self.key_index.remove(object.key());
            object.set_key(key);
            self.key_index.insert(object.key().to_string(), id);
        }
        Ok(id)
    }

    /// Inserts a freehand draw layer with at least one non-empty stroke.
    pub fn add_draw(
        &mut self,
        name: impl Into<String>,
        draw: Draw,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        if draw.strokes.is_empty() || draw.strokes.iter().any(|s| s.points.is_empty()) {
            return Err(DocumentError::InvalidDraw);
        }
        self.insert_object(name.into(), Payload::Draw(draw), transform, parent)
    }

    /// Inserts a straight line or arrow segment.
    pub fn add_line(
        &mut self,
        name: impl Into<String>,
        line: Line,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.insert_object(name.into(), Payload::Line(line), transform, parent)
    }

    /// Inserts a flow connector at the document root.
    ///
    /// Every attached end must target a live, non-flow object.
    pub fn add_flow(
        &mut self,
        name: impl Into<String>,
        flow: crate::data::Flow,
    ) -> Result<ObjectId, DocumentError> {
        if let Some(bad) = flow.targets().find(|&t| !self.is_flow_target(t)) {
            return Err(DocumentError::MissingObject(bad));
        }
        self.insert_object(
            name.into(),
            Payload::Flow(flow),
            Transform2D::IDENTITY,
            None,
        )
    }

    /// Inserts a processing or output node object.
    pub fn add_node(
        &mut self,
        name: impl Into<String>,
        mut node: NodePayload,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        node.sync_height();
        self.insert_object(name.into(), Payload::Node(node), transform, parent)
    }

    /// Replaces the payload record in place and refreshes the spatial index.
    ///
    /// Retains any assets referenced by `payload` before releasing those of the
    /// replaced payload so shared or sole-owner assets are never evicted early.
    pub fn replace_payload(&mut self, id: ObjectId, payload: Payload) -> bool {
        if let Payload::Path(path) = &payload
            && !path.is_valid()
        {
            return false;
        }
        if let Payload::Draw(draw) = &payload
            && (draw.strokes.is_empty() || draw.strokes.iter().any(|s| s.points.is_empty()))
        {
            return false;
        }
        let Some(object) = self.objects.get(id) else {
            return false;
        };
        let payload_id = object.payload();
        if !self.retain_payload_checked(&payload) {
            return false;
        }
        let Some(slot) = self.payloads.get_mut(payload_id) else {
            self.release_payload(&payload);
            return false;
        };
        let previous = std::mem::replace(slot, payload);
        self.release_payload(&previous);
        if !matches!(
            self.payloads.get(payload_id),
            Some(Payload::Node(n)) if n.kind() == NodeKind::ImageOutput
        ) && let Some(preview_asset) = self.output_previews.remove(&id)
        {
            self.assets.release(preview_asset);
            self.output_preview_generation = self.output_preview_generation.wrapping_add(1);
        }
        if let Some(object) = self.objects.get_mut(id) {
            object.bump_generation();
        }
        self.index_object(id);
        true
    }

    /// Copies the object record and payload. Image bytes stay in the same `Arc`.
    ///
    /// The copy gets a fresh [`Object::key`] and drops any frame source link, so
    /// a duplicated frame is an independent instance rather than a sync target.
    pub fn clone_object(&mut self, id: ObjectId) -> Option<ObjectId> {
        let object = self.objects.get(id)?.clone();
        let mut payload = self.payloads.get(object.payload())?.clone();
        if let Payload::Frame(frame) = &mut payload {
            frame.source = None;
        }
        if !self.retain_payload_checked(&payload) {
            return None;
        }
        let payload_id = self.payloads.insert(payload);
        let z_index = self.alloc_z();
        let clone = Object::new(
            object.name().to_string(),
            object.parent(),
            object.transform(),
            z_index,
            payload_id,
        )
        .with_meta(object.meta().clone())
        .with_original_name(object.original_name().to_string());
        let obj_key = clone.key().to_string();
        let id = self.objects.insert(clone);
        self.key_index.insert(obj_key, id);
        self.index_object(id);
        Some(id)
    }

    pub fn remove_object(&mut self, id: ObjectId) -> bool {
        let (parent, payload_id, key) = {
            let Some(object) = self.objects.get(id) else {
                return false;
            };
            (object.parent(), object.payload(), object.key().to_string())
        };
        self.prune_group_ports_targeting(id);
        self.detach_connections(id);
        self.detach_flows_from(id);
        self.reparent_children(id, parent);
        self.objects.remove(id);
        self.key_index.remove(&key);
        if let Some(preview_asset) = self.output_previews.remove(&id) {
            self.assets.release(preview_asset);
            self.output_preview_generation = self.output_preview_generation.wrapping_add(1);
        }
        if let Some(removed) = self.payloads.remove(payload_id) {
            self.release_payload(&removed);
        }
        self.index.remove(id);
        true
    }

    /// Returns the persisted cached preview [`AssetId`] for an `ImageOutput` node, if any.
    pub fn output_preview(&self, id: ObjectId) -> Option<AssetId> {
        let is_output = matches!(
            self.object_payload_ref(id),
            Some(Payload::Node(n)) if n.kind() == NodeKind::ImageOutput
        );
        if !is_output {
            return None;
        }
        self.output_previews.get(&id).copied()
    }

    /// Monotonic counter incremented whenever any `output_previews` entry changes or is cleared.
    pub fn output_preview_generation(&self) -> u64 {
        self.output_preview_generation
    }

    /// Stores encoded preview cache bytes for an `ImageOutput` node without altering history.
    pub fn set_output_preview_bytes(&mut self, id: ObjectId, bytes: &[u8]) -> Option<AssetId> {
        if bytes.is_empty()
            || !matches!(
                self.object_payload_ref(id),
                Some(Payload::Node(n)) if n.kind() == NodeKind::ImageOutput
            )
        {
            return None;
        }
        let asset = self.assets.insert(bytes);
        if self.output_previews.get(&id) == Some(&asset) {
            self.assets.release(asset);
            return Some(asset);
        }
        if let Some(old) = self.output_previews.insert(id, asset) {
            self.assets.release(old);
        }
        self.output_preview_generation = self.output_preview_generation.wrapping_add(1);
        Some(asset)
    }

    /// Attaches an already-staged archive asset as an `ImageOutput` cached preview.
    pub(crate) fn set_output_preview_staged(&mut self, id: ObjectId, asset: AssetId) -> bool {
        if !matches!(
            self.object_payload_ref(id),
            Some(Payload::Node(n)) if n.kind() == NodeKind::ImageOutput
        ) {
            return false;
        }
        if !self.assets.retain(asset) {
            return false;
        }
        if let Some(old) = self.output_previews.insert(id, asset) {
            self.assets.release(old);
        }
        self.output_preview_generation = self.output_preview_generation.wrapping_add(1);
        true
    }

    /// Removes and releases the cached preview asset for `id`, if present.
    pub fn clear_output_preview(&mut self, id: ObjectId) -> bool {
        if let Some(old) = self.output_previews.remove(&id) {
            self.assets.release(old);
            self.output_preview_generation = self.output_preview_generation.wrapping_add(1);
            true
        } else {
            false
        }
    }

    pub(crate) fn snapshot(&self, id: ObjectId) -> Option<ObjectState> {
        let object = self.objects.get(id)?;
        let payload = self.payloads.get(object.payload()).cloned()?;
        Some(ObjectState {
            name: object.name().to_string(),
            parent: object.parent(),
            transform: object.transform(),
            z_index: object.z_index(),
            generation: object.generation(),
            payload_id: object.payload(),
            payload,
            key: object.key().to_string(),
            meta: object.meta().clone(),
            original_name: object.original_name().to_string(),
        })
    }

    pub(crate) fn children(&self, parent: ObjectId) -> Vec<ObjectId> {
        self.objects
            .iter()
            .filter(|(_, object)| object.parent() == Some(parent))
            .map(|(id, _)| id)
            .collect()
    }

    /// Inserts `state` at `id` when undo or redo still owns that slot.
    pub(crate) fn restore_object(&mut self, id: ObjectId, state: &ObjectState) -> bool {
        if self.objects.contains(id) {
            return false;
        }
        if !self.retain_payload_checked(&state.payload) {
            return false;
        }
        if !self
            .payloads
            .restore(state.payload_id, state.payload.clone())
        {
            self.release_payload(&state.payload);
            return false;
        }
        let mut object = Object::new(
            state.name.clone(),
            state.parent,
            state.transform,
            state.z_index,
            state.payload_id,
        )
        .with_key(state.key.clone())
        .with_meta(state.meta.clone())
        .with_original_name(state.original_name.clone());
        object.set_generation(state.generation);
        let obj_key = object.key().to_string();
        if !self.objects.restore(id, object) {
            self.payloads.remove(state.payload_id);
            self.release_payload(&state.payload);
            return false;
        }
        self.key_index.insert(obj_key, id);
        if state.z_index >= self.next_z {
            self.next_z = state.z_index.saturating_add(1);
        }
        self.index_object(id);
        true
    }

    pub(crate) fn retain_payload_checked(&mut self, payload: &Payload) -> bool {
        let mut retained = Vec::new();
        let mut missing = false;
        payload.for_each_asset(&mut |asset| {
            if missing {
                return;
            }
            if self.assets.retain(asset) {
                retained.push(asset);
            } else if self.assets.get(asset).is_none() {
                // Recovered objects may keep a missing asset id and still load.
            } else {
                missing = true;
            }
        });
        if missing {
            for asset in retained {
                self.assets.release(asset);
            }
            return false;
        }
        true
    }

    pub(crate) fn retain_payload(&mut self, payload: &Payload) {
        payload.for_each_asset(&mut |asset| {
            self.assets.retain(asset);
        });
    }

    pub(crate) fn release_payload(&mut self, payload: &Payload) {
        payload.for_each_asset(&mut |asset| {
            self.assets.release(asset);
        });
    }

    pub fn set_transform(&mut self, id: ObjectId, transform: Transform2D) -> bool {
        let updated = match self.objects.get_mut(id) {
            Some(object) => {
                object.set_transform(transform);
                true
            }
            None => false,
        };
        if updated {
            self.index_object(id);
        }
        updated
    }

    pub(crate) fn set_z_index(&mut self, id: ObjectId, z_index: i32) -> bool {
        let Some(object) = self.objects.get_mut(id) else {
            return false;
        };
        object.set_z_index(z_index);
        if z_index >= self.next_z {
            self.next_z = z_index.saturating_add(1);
        }
        self.index_object(id);
        true
    }

    /// Live object ids back-to-front: by `z_index`, then by id for ties.
    pub fn stack_order(&self) -> Vec<ObjectId> {
        let mut ids: Vec<(i32, ObjectId)> = self
            .objects
            .iter()
            .map(|(id, object)| (object.z_index(), id))
            .collect();
        ids.sort_by_key(|(z, id)| (*z, id.index(), id.generation()));
        ids.into_iter().map(|(_, id)| id).collect()
    }

    pub(crate) fn set_name(&mut self, id: ObjectId, name: String) -> bool {
        self.objects
            .get_mut(id)
            .is_some_and(|object| object.set_name(name))
    }

    pub(crate) fn set_original_name(&mut self, id: ObjectId, original_name: String) -> bool {
        self.objects
            .get_mut(id)
            .is_some_and(|object| object.set_original_name(original_name))
    }

    pub fn set_parent(
        &mut self,
        id: ObjectId,
        parent: Option<ObjectId>,
    ) -> Result<(), DocumentError> {
        if self.objects.get(id).is_none() {
            return Err(DocumentError::MissingObject(id));
        }
        self.require_parent(parent)?;
        if let Some(parent_id) = parent {
            if matches!(self.object_payload(parent_id), Some(Payload::Flow(_))) {
                return Err(DocumentError::InvalidParent(parent_id));
            }
            if matches!(self.object_payload(id), Some(Payload::Flow(_)))
                && !crate::data::flow_can_belong_to_container(self, id, parent_id)
            {
                return Err(DocumentError::InvalidParent(parent_id));
            }
            if self.creates_cycle(id, parent_id) {
                return Err(DocumentError::ParentCycle(id));
            }
        }
        self.objects.get_mut(id).unwrap().set_parent(parent);
        Ok(())
    }

    fn insert_object(
        &mut self,
        name: String,
        payload: Payload,
        transform: Transform2D,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, DocumentError> {
        self.require_parent(parent)?;
        if let Some(parent_id) = parent
            && matches!(self.object_payload(parent_id), Some(Payload::Flow(_)))
        {
            return Err(DocumentError::InvalidParent(parent_id));
        }
        let payload_id = self.payloads.insert(payload);
        let z_index = self.alloc_z();
        let object = Object::new(name, parent, transform, z_index, payload_id);
        let obj_key = object.key().to_string();
        let id = self.objects.insert(object);
        self.key_index.insert(obj_key, id);
        self.index_object(id);
        Ok(id)
    }

    fn index_object(&mut self, id: ObjectId) {
        // Flow bounds follow their targets, so a stored box would go stale.
        if matches!(self.object_payload_ref(id), Some(Payload::Flow(_))) {
            self.index.remove(id);
            return;
        }
        let Some(aabb) = self.world_aabb(id) else {
            self.index.remove(id);
            return;
        };
        let Some(z) = self.objects.get(id).map(|object| object.z_index()) else {
            self.index.remove(id);
            return;
        };
        self.index.upsert(id, z, aabb);
    }

    fn alloc_z(&mut self) -> i32 {
        let z = self.next_z;
        self.next_z = self.next_z.saturating_add(1);
        z
    }

    fn require_parent(&self, parent: Option<ObjectId>) -> Result<(), DocumentError> {
        if let Some(parent) = parent
            && self.objects.get(parent).is_none()
        {
            return Err(DocumentError::MissingParent(parent));
        }
        Ok(())
    }

    fn creates_cycle(&self, id: ObjectId, mut parent: ObjectId) -> bool {
        let mut guard = 0;
        let limit = self.objects.len().saturating_add(1);
        loop {
            if parent == id {
                return true;
            }
            guard += 1;
            if guard > limit {
                return true;
            }
            match self.objects.get(parent).and_then(|object| object.parent()) {
                Some(next) => parent = next,
                None => return false,
            }
        }
    }

    fn reparent_children(&mut self, id: ObjectId, new_parent: Option<ObjectId>) {
        let children: Vec<ObjectId> = self
            .objects
            .iter()
            .filter(|(_, object)| object.parent() == Some(id))
            .map(|(child, _)| child)
            .collect();
        for child in children {
            if let Some(object) = self.objects.get_mut(child) {
                object.set_parent(new_parent);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::math::Vec2;

    fn rect(doc: &mut Document, name: &str) -> ObjectId {
        doc.add_path(
            name,
            VectorPath::rectangle(10.0, 20.0, 0.0),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap()
    }

    #[test]
    fn rectangle_tracks_z_parent_and_world_bounds() {
        let mut doc = Document::new();
        let frame = rect(&mut doc, "frame");
        let child = doc
            .add_path(
                "child",
                VectorPath::rectangle(4.0, 4.0, 0.0),
                Transform2D {
                    translation: Vec2::new(3.0, 5.0),
                    ..Transform2D::IDENTITY
                },
                Some(frame),
            )
            .unwrap();
        assert_eq!(doc.object(frame).unwrap().z_index(), 0);
        assert_eq!(doc.object(child).unwrap().z_index(), 1);
        assert_eq!(doc.object(child).unwrap().parent(), Some(frame));
        let aabb = doc.world_aabb(child).unwrap();
        assert_eq!(aabb.min, Vec2::new(3.0, 5.0));
        assert_eq!(aabb.max, Vec2::new(7.0, 9.0));
        assert!(matches!(doc.object_payload(child), Some(Payload::Path(_))));
    }

    #[test]
    fn missing_parent_inserts_nothing() {
        let mut doc = Document::new();
        let missing = ObjectId::from_parts(9, 1).unwrap();
        let err = doc
            .add_path(
                "x",
                VectorPath::rectangle(1.0, 1.0, 0.0),
                Transform2D::IDENTITY,
                Some(missing),
            )
            .unwrap_err();
        assert_eq!(err, DocumentError::MissingParent(missing));
        assert_eq!(doc.object_count(), 0);
    }

    #[test]
    fn duplicate_image_bytes_share_one_asset() {
        let mut doc = Document::new();
        let pixels = b"same-image-bytes";
        let a = doc
            .add_image("a", 8.0, 8.0, pixels, Transform2D::IDENTITY, None)
            .unwrap();
        let ptr = Arc::as_ptr(&doc.asset_bytes(image_asset(&doc, a)).unwrap());
        let b = doc
            .add_image("b", 8.0, 8.0, pixels, Transform2D::IDENTITY, None)
            .unwrap();
        let asset_a = image_asset(&doc, a);
        let asset_b = image_asset(&doc, b);
        assert_eq!(asset_a, asset_b);
        assert_eq!(doc.asset_count(), 1);
        assert_eq!(doc.asset_refs(asset_a), 2);
        assert_eq!(Arc::as_ptr(&doc.asset_bytes(asset_a).unwrap()), ptr);
        assert_ne!(
            doc.object(a).unwrap().payload(),
            doc.object(b).unwrap().payload()
        );
    }

    #[test]
    fn clone_object_keeps_the_pixel_allocation() {
        let mut doc = Document::new();
        let pixels = b"pixel-buffer";
        let original = doc
            .add_image("photo", 12.0, 9.0, pixels, Transform2D::IDENTITY, None)
            .unwrap();
        let asset = image_asset(&doc, original);
        let ptr = Arc::as_ptr(&doc.asset_bytes(asset).unwrap());
        let cloned = doc.clone_object(original).unwrap();
        assert_ne!(original, cloned);
        assert_eq!(image_asset(&doc, cloned), asset);
        assert_ne!(
            doc.object(original).unwrap().payload(),
            doc.object(cloned).unwrap().payload()
        );
        assert_eq!(doc.asset_refs(asset), 2);
        assert_eq!(doc.asset_count(), 1);
        assert_eq!(Arc::as_ptr(&doc.asset_bytes(asset).unwrap()), ptr);
        assert_eq!(&doc.asset_bytes(asset).unwrap()[..], pixels);
    }

    #[test]
    fn removing_the_last_image_frees_the_asset() {
        let mut doc = Document::new();
        let id = doc
            .add_image("photo", 2.0, 2.0, b"pixels", Transform2D::IDENTITY, None)
            .unwrap();
        let asset = image_asset(&doc, id);
        let held = doc.asset_bytes(asset).unwrap();
        assert!(doc.remove_object(id));
        assert!(doc.object(id).is_none());
        assert!(doc.asset_bytes(asset).is_none());
        assert_eq!(Arc::strong_count(&held), 1);
        assert!(!doc.remove_object(id));
    }

    #[test]
    fn remove_reparents_children_to_the_grandparent() {
        let mut doc = Document::new();
        let root = rect(&mut doc, "root");
        let mid = doc
            .add_path(
                "mid",
                VectorPath::rectangle(1.0, 1.0, 0.0),
                Transform2D::IDENTITY,
                Some(root),
            )
            .unwrap();
        let leaf = doc
            .add_path(
                "leaf",
                VectorPath::rectangle(1.0, 1.0, 0.0),
                Transform2D::IDENTITY,
                Some(mid),
            )
            .unwrap();
        assert!(doc.remove_object(mid));
        assert_eq!(doc.object(leaf).unwrap().parent(), Some(root));
    }

    #[test]
    fn set_parent_rejects_cycles() {
        let mut doc = Document::new();
        let a = rect(&mut doc, "a");
        let b = doc
            .add_path(
                "b",
                VectorPath::rectangle(1.0, 1.0, 0.0),
                Transform2D::IDENTITY,
                Some(a),
            )
            .unwrap();
        assert_eq!(
            doc.set_parent(a, Some(b)),
            Err(DocumentError::ParentCycle(a))
        );
        assert_eq!(doc.object(a).unwrap().parent(), None);
    }

    #[test]
    fn hit_test_picks_the_front_object_and_follows_moves() {
        let mut doc = Document::new();
        let back = doc
            .add_path(
                "back",
                VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let front = doc
            .add_path(
                "front",
                VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let aside = doc
            .add_path(
                "aside",
                VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D {
                    translation: Vec2::new(100.0, 0.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        assert_eq!(doc.hit_test(Vec2::new(4.0, 4.0)), Some(front));
        assert_eq!(doc.hit_test(Vec2::new(104.0, 4.0)), Some(aside));
        assert_eq!(doc.hit_test(Vec2::new(-1.0, -1.0)), None);

        doc.set_transform(
            front,
            Transform2D {
                translation: Vec2::new(50.0, 50.0),
                ..Transform2D::IDENTITY
            },
        );
        assert_eq!(doc.hit_test(Vec2::new(4.0, 4.0)), Some(back));
        assert_eq!(doc.hit_test(Vec2::new(55.0, 55.0)), Some(front));
        let visible = doc.query_viewport(Aabb {
            min: Vec2::new(50.0, 50.0),
            max: Vec2::new(60.0, 60.0),
        });
        assert_eq!(visible, vec![front]);
        assert!(doc.remove_object(front));
        assert_eq!(doc.hit_test(Vec2::new(55.0, 55.0)), None);
    }

    #[test]
    fn viewport_query_on_ten_thousand_objects_returns_the_visible_cells() {
        let mut doc = Document::new();
        let mut ids = Vec::with_capacity(10_000);
        for y in 0..100 {
            for x in 0..100 {
                let id = doc
                    .add_path(
                        "cell",
                        VectorPath::rectangle(10.0, 10.0, 0.0),
                        Transform2D {
                            translation: Vec2::new(x as f32 * 20.0, y as f32 * 20.0),
                            ..Transform2D::IDENTITY
                        },
                        None,
                    )
                    .unwrap();
                ids.push(id);
            }
        }
        let visible = doc.query_viewport(Aabb {
            min: Vec2::new(0.0, 0.0),
            max: Vec2::new(25.0, 25.0),
        });
        assert_eq!(visible.len(), 4);
        assert!(visible.len() < ids.len());

        let expected = ids[20 * 100 + 10];
        let one = doc.query_viewport(Aabb {
            min: Vec2::new(200.0, 400.0),
            max: Vec2::new(209.0, 409.0),
        });
        assert_eq!(one, vec![expected]);
        assert_eq!(doc.hit_test(Vec2::new(205.0, 405.0)), Some(expected));
        assert_eq!(doc.hit_test(Vec2::new(15.0, 15.0)), None);
    }

    #[test]
    fn a_path_with_one_point_is_rejected() {
        let mut doc = Document::new();
        let err = doc
            .add_path(
                "short",
                VectorPath::from_parts(vec![crate::PathPoint::corner(Vec2::ZERO)], false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap_err();
        assert_eq!(err, DocumentError::InvalidPath);
        assert_eq!(doc.object_count(), 0);
        let id = rect(&mut doc, "box");
        assert!(!doc.replace_payload(
            id,
            Payload::Path(VectorPath::from_parts(
                vec![crate::PathPoint::corner(Vec2::ZERO)],
                true,
            )),
        ));
        assert!(
            matches!(doc.object_payload(id), Some(Payload::Path(path)) if path.primary_points().len() == 4)
        );
    }

    #[test]
    fn hit_test_clicks_through_compound_path_hole_to_object_behind() {
        let mut doc = Document::new();
        let behind = doc
            .add_path(
                "behind",
                VectorPath::rectangle(100.0, 100.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let outer = duckx_geom::SubPath::new(
            vec![
                duckx_geom::PathAnchor::corner(duckx_geom::Point::new(0.0, 0.0)),
                duckx_geom::PathAnchor::corner(duckx_geom::Point::new(100.0, 0.0)),
                duckx_geom::PathAnchor::corner(duckx_geom::Point::new(100.0, 100.0)),
                duckx_geom::PathAnchor::corner(duckx_geom::Point::new(0.0, 100.0)),
            ],
            true,
        );
        let hole = duckx_geom::SubPath::new(
            vec![
                duckx_geom::PathAnchor::corner(duckx_geom::Point::new(25.0, 25.0)),
                duckx_geom::PathAnchor::corner(duckx_geom::Point::new(75.0, 25.0)),
                duckx_geom::PathAnchor::corner(duckx_geom::Point::new(75.0, 75.0)),
                duckx_geom::PathAnchor::corner(duckx_geom::Point::new(25.0, 75.0)),
            ],
            true,
        );
        let donut = doc
            .add_path(
                "donut",
                VectorPath::from_geometry(duckx_geom::PathData::new(
                    vec![outer, hole],
                    duckx_geom::FillRule::EvenOdd,
                )),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        // Clicking the ring hits the front donut.
        assert_eq!(doc.hit_test(Vec2::new(10.0, 10.0)), Some(donut));
        // Clicking inside the hole passes through to `behind`.
        assert_eq!(doc.hit_test(Vec2::new(50.0, 50.0)), Some(behind));
    }

    #[test]
    fn hit_test_passes_through_empty_clip_group_region() {
        let mut doc = Document::new();
        let behind = doc
            .add_path(
                "behind",
                VectorPath::rectangle(100.0, 100.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        // Small mask in the top-left; large image covers most of the canvas.
        let mask = doc
            .add_path(
                "mask",
                VectorPath::rectangle(30.0, 30.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let photo = doc
            .add_image("photo", 100.0, 100.0, b"px", Transform2D::IDENTITY, None)
            .unwrap();
        let mut clip = crate::data::Group::new(100.0, 100.0);
        clip.clip = true;
        let group = doc
            .add_group("clip", clip, Transform2D::IDENTITY, None)
            .unwrap();
        doc.set_parent(mask, Some(group)).unwrap();
        doc.set_parent(photo, Some(group)).unwrap();

        // Inside the mask silhouette → Clip Group (promoted from children).
        assert_eq!(doc.hit_test(Vec2::new(10.0, 10.0)), Some(group));
        // Inside the image AABB but outside the mask → passes through to `behind`.
        assert_eq!(doc.hit_test(Vec2::new(80.0, 80.0)), Some(behind));
    }

    fn image_asset(doc: &Document, id: ObjectId) -> AssetId {
        match doc.object_payload(id) {
            Some(Payload::Image(image)) => image.asset,
            other => panic!("expected image payload, got {other:?}"),
        }
    }
}
