//! Turns stored image bytes into GPU textures using a frame-budgeted upload queue.
//!
//! Decode and RGBA->BGRA swizzle run on the bounded worker pool inside
//! `duckx-render::DecodeCache`. This module prioritizes visible assets and
//! uploads a bounded number of textures per frame so large drops stay responsive.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

use duckx_core::{
    Aabb, AssetId, Document, FillRule, ObjectId, PathData, Payload, Rgba as CoreRgba, Transform2D,
    Vec2, VectorPath, inset_poly,
};
use duckx_render::{
    ComicRasterSource, DecodeCache, DecodeState, DecodedImage, ImageMetadata, PathGeometryCache,
    RasterItem, RasterItemKind, RasterTextFont,
};
use gpui::{RenderImage, Window};
use gpui_duckx::CanvasHitMask;
use image::{Frame as ImageFrame, ImageBuffer, Rgba};
use smallvec::SmallVec;

use crate::clip_mask::{
    ClipBakeOutput, ClipBakePool, ClipBakeRequest, ancestor_clip_masks_world_cached,
    clip_zoom_bucket, effective_clip_scale, has_ancestor_clip_group, is_clip_mask_object,
};
use crate::comic_bake::{
    COMIC_PREVIEW_MAX_DIM, ComicBakePool, ComicBakeRequest, ComicPanelKey,
    comic_panel_can_use_direct_gpu, comic_panel_rotated_aabb, comic_target_max_dim,
};

const SPIN_LIMIT: usize = 16;
/// Longest edge of a rotated upload. The unrotated frame keeps the decoded size.
const SPIN_EDGE: u32 = 1024;
/// Maximum newly-decoded textures uploaded to GPUI per render frame.
const MAX_UPLOADS_PER_FRAME: usize = 3;
/// Maximum async Comic panel textures uploaded to GPUI per render frame.
const MAX_COMIC_UPLOADS_PER_FRAME: usize = 6;
/// Soft LRU cap on cached Comic panel textures kept in GPU memory.
const MAX_CACHED_COMIC_BAKES: usize = 128;
/// Maximum async Clip Group textures uploaded to GPUI per render frame.
const MAX_CLIP_UPLOADS_PER_FRAME: usize = 2;
/// Soft LRU cap on cached Clip Group textures kept in GPU memory.
const MAX_CACHED_CLIP_BAKES: usize = 64;
/// Screen-pixel hit tolerance for alpha-channel `Payload::Image` hit masks.
const IMAGE_HIT_MASK_TOLERANCE_PX: u8 = 1;

#[derive(Clone, Debug)]
pub struct BakedPanelImage {
    pub texture: Arc<RenderImage>,
    pub aabb: (f32, f32, f32, f32),
    /// True while a newer bake for changed panel geometry (resize/seam/rotate) is in flight.
    pub geometry_stale: bool,
}

struct ComicPanelBakeEntry {
    content_fingerprint: u64,
    geometry_fingerprint: u64,
    baked_max_dim: f32,
    is_preview: bool,
    geometry_stale: bool,
    last_seq: u64,
    last_used_tick: u64,
    texture: Arc<RenderImage>,
    aabb: (f32, f32, f32, f32),
}

/// Clip Group bake: texture with world-relative AABB and alpha hit mask, or empty.
#[derive(Clone, Debug)]
pub enum BakedClipContent {
    Image {
        texture: Arc<RenderImage>,
        rel_aabb: (f32, f32, f32, f32),
        hit_mask: Option<CanvasHitMask>,
    },
    Empty,
}

struct ClipBakeEntry {
    content_fingerprint: u64,
    baked_scale: f32,
    is_preview: bool,
    last_seq: u64,
    last_used_tick: u64,
    content: BakedClipContent,
}

pub struct ImageGallery {
    decode: DecodeCache,
    metadata: HashMap<AssetId, Option<ImageMetadata>>,
    path_metadata: HashMap<String, Option<ImageMetadata>>,
    gpu: HashMap<AssetId, Arc<RenderImage>>,
    hit_masks: HashMap<AssetId, CanvasHitMask>,
    hit_mask_snapshot: Arc<HashMap<AssetId, CanvasHitMask>>,
    hit_mask_snapshot_dirty: bool,
    spun: HashMap<(AssetId, i32), Arc<RenderImage>>,
    spin_order: Vec<(AssetId, i32)>,
    comic_panels: HashMap<ComicPanelKey, ComicPanelBakeEntry>,
    comic_panel_snapshot: Arc<HashMap<ComicPanelKey, BakedPanelImage>>,
    comic_snapshot_dirty: bool,
    comic_bakes: ComicBakePool,
    live_comic_grids: HashSet<ObjectId>,
    live_comic_panels: HashSet<ComicPanelKey>,
    has_any_comic_grid: bool,
    comic_topology_epoch: Option<u64>,
    comic_frame_tick: u64,
    clipped_objects: HashMap<ObjectId, ClipBakeEntry>,
    clipped_object_snapshot: Arc<HashMap<ObjectId, BakedClipContent>>,
    clip_snapshot_dirty: bool,
    clip_bakes: ClipBakePool,
    live_clip_objects: HashSet<ObjectId>,
    clip_frame_tick: u64,
    live_assets: HashSet<AssetId>,
    live_output_previews: HashSet<AssetId>,
    live_assets_epoch: Option<u64>,
    has_any_clip_group: bool,
    clip_topology_epoch: Option<u64>,
}

impl ImageGallery {
    pub fn new() -> Self {
        Self {
            decode: DecodeCache::new(),
            metadata: HashMap::new(),
            path_metadata: HashMap::new(),
            gpu: HashMap::new(),
            hit_masks: HashMap::new(),
            hit_mask_snapshot: Arc::new(HashMap::new()),
            hit_mask_snapshot_dirty: false,
            spun: HashMap::new(),
            spin_order: Vec::new(),
            comic_panels: HashMap::new(),
            comic_panel_snapshot: Arc::new(HashMap::new()),
            comic_snapshot_dirty: false,
            comic_bakes: ComicBakePool::new(),
            live_comic_grids: HashSet::new(),
            live_comic_panels: HashSet::new(),
            has_any_comic_grid: false,
            comic_topology_epoch: None,
            comic_frame_tick: 0,
            clipped_objects: HashMap::new(),
            clipped_object_snapshot: Arc::new(HashMap::new()),
            clip_snapshot_dirty: false,
            clip_bakes: ClipBakePool::new(),
            live_clip_objects: HashSet::new(),
            clip_frame_tick: 0,
            live_assets: HashSet::new(),
            live_output_previews: HashSet::new(),
            live_assets_epoch: None,
            has_any_clip_group: false,
            clip_topology_epoch: None,
        }
    }

    /// Invalidates cached per-epoch scans (for example when replacing the open document).
    pub fn invalidate_sync_cache(&mut self) {
        self.live_assets_epoch = None;
        self.live_output_previews.clear();
        self.path_metadata.clear();
        self.live_comic_grids.clear();
        self.live_comic_panels.clear();
        self.has_any_comic_grid = false;
        self.comic_topology_epoch = None;
        self.comic_bakes.clear_pending();
        self.live_clip_objects.clear();
        self.has_any_clip_group = false;
        self.clip_topology_epoch = None;
        self.clip_bakes.clear_pending();
    }

    pub fn decoded(&self, asset: AssetId) -> Option<&DecodedImage> {
        self.decode.get(asset)
    }

    pub fn image_metadata(&mut self, asset: AssetId, bytes: &[u8]) -> Option<&ImageMetadata> {
        self.metadata
            .entry(asset)
            .or_insert_with(|| duckx_render::inspect_image_metadata(bytes))
            .as_ref()
    }

    pub fn path_image_metadata(&mut self, path: &str) -> Option<&ImageMetadata> {
        if !self.path_metadata.contains_key(path) {
            let meta = duckx_render::inspect_image_metadata_from_path(Path::new(path));
            self.path_metadata.insert(path.to_string(), meta);
        }
        self.path_metadata.get(path).and_then(Option::as_ref)
    }

    pub fn invalidate_path_metadata(&mut self, path: &str) {
        self.path_metadata.remove(path);
    }

    pub fn is_uploaded(&self, asset: AssetId) -> bool {
        self.gpu.contains_key(&asset)
    }

    pub fn uploaded(&self, asset: AssetId) -> Option<Arc<RenderImage>> {
        self.gpu.get(&asset).cloned()
    }

    /// Registers a pre-decoded and pre-uploaded image under `id` so the next canvas frame
    /// renders immediately without a background decode/upload round-trip.
    pub fn insert_ready(
        &mut self,
        id: AssetId,
        decoded: DecodedImage,
        gpu_image: Arc<RenderImage>,
    ) {
        self.decode.insert_ready(id, decoded);
        self.cache_hit_mask_for(id);
        self.gpu.entry(id).or_insert(gpu_image);
        self.live_assets.insert(id);
        self.invalidate_sync_cache();
    }

    fn cache_hit_mask_for(&mut self, id: AssetId) {
        let Some(alpha) = self.decode.alpha_mask(id) else {
            if self.hit_masks.remove(&id).is_some() {
                self.hit_mask_snapshot_dirty = true;
            }
            return;
        };
        if let Some(mask) = CanvasHitMask::from_packed_local(
            alpha.width,
            alpha.height,
            Arc::clone(&alpha.bits),
            IMAGE_HIT_MASK_TOLERANCE_PX,
        ) {
            self.hit_masks.insert(id, mask);
            self.hit_mask_snapshot_dirty = true;
        }
    }

    pub fn hit_mask_map(&mut self) -> Arc<HashMap<AssetId, CanvasHitMask>> {
        if self.hit_mask_snapshot_dirty {
            self.hit_mask_snapshot = Arc::new(self.hit_masks.clone());
            self.hit_mask_snapshot_dirty = false;
        }
        Arc::clone(&self.hit_mask_snapshot)
    }

    /// Returns `Some(progress)` while an image is queued, decoding, or waiting for GPU upload,
    /// or `None` when its GPU texture is uploaded or decoding permanently failed.
    pub fn asset_loading_progress(&self, asset: AssetId) -> Option<Option<f32>> {
        if self.gpu.contains_key(&asset) {
            return None;
        }
        match self.decode.state(asset) {
            None | Some(DecodeState::Queued) => Some(Some(0.12)),
            Some(DecodeState::Decoding) => Some(None),
            Some(DecodeState::Ready) => Some(Some(0.9)),
            Some(DecodeState::Failed) => None,
        }
    }

    /// Cancels every queued or running decode job and returns their [`AssetId`]s.
    pub fn cancel_pending_decodes(&mut self) -> Vec<AssetId> {
        self.decode.cancel_all_pending()
    }

    /// Starts missing decodes (prioritizing `visible_assets`) and uploads up to
    /// `MAX_UPLOADS_PER_FRAME` ready textures using pre-swizzled BGRA buffers.
    ///
    /// Returns `true` while decode threads or pending GPU uploads remain.
    pub fn sync(
        &mut self,
        window: &mut Window,
        document: &Document,
        doc_epoch: u64,
        modal_active: bool,
        visible_assets: &HashSet<AssetId>,
        needed_output_previews: &HashSet<AssetId>,
    ) -> bool {
        self.decode.poll();
        if modal_active
            || self.live_assets_epoch != Some(doc_epoch)
            || self.live_output_previews != *needed_output_previews
        {
            let mut live: HashSet<AssetId> = HashSet::new();
            for (_, object) in document.iter_objects() {
                if let Some(payload) = document.payload_ref(object.payload())
                    && !matches!(payload, Payload::Svg(_) | Payload::AnimatedImage(_))
                {
                    payload.for_each_asset(&mut |asset| {
                        live.insert(asset);
                    });
                }
            }
            live.extend(needed_output_previews.iter().copied());
            self.drop_stale(window, &live);
            self.live_assets = live;
            self.live_output_previews = needed_output_previews.clone();
            self.live_assets_epoch = (!modal_active).then_some(doc_epoch);
        }

        if !self.decode.pending()
            && self.live_assets.iter().all(|id| {
                self.gpu.contains_key(id) || self.decode.state(*id) == Some(DecodeState::Failed)
            })
        {
            return false;
        }

        // Request visible assets with priority first, then remaining offscreen assets.
        let mut ordered_live: Vec<AssetId> = Vec::with_capacity(self.live_assets.len());
        for &id in &self.live_assets {
            if visible_assets.contains(&id) {
                ordered_live.push(id);
            }
        }
        for &id in &self.live_assets {
            if !visible_assets.contains(&id) {
                ordered_live.push(id);
            }
        }

        for &id in &ordered_live {
            let Some(bytes) = document.asset_bytes(id) else {
                continue;
            };
            if visible_assets.contains(&id) {
                self.decode.request_priority(id, bytes);
            } else {
                self.decode.request(id, bytes);
            }
        }
        self.decode.prioritize(visible_assets);

        // Frame-budgeted GPU upload (visible assets first).
        let mut uploads_left = MAX_UPLOADS_PER_FRAME;
        let mut pending_upload = false;
        for &id in &ordered_live {
            if self.gpu.contains_key(&id) || self.decode.state(id) != Some(DecodeState::Ready) {
                continue;
            }
            if uploads_left == 0 {
                pending_upload = true;
                break;
            }
            let image = if let Some((w, h, bgra)) = self.decode.take_bgra(id) {
                upload_bgra(w, h, bgra)
            } else if let Some(decoded) = self.decode.get(id) {
                upload_rgba(decoded.width, decoded.height, &decoded.rgba)
            } else {
                None
            };
            if let Some(image) = image {
                self.gpu.insert(id, image);
                self.cache_hit_mask_for(id);
                uploads_left -= 1;
            }
        }

        self.decode.pending() || pending_upload
    }

    /// Schedules background CPU bakes for visible Comic Grid panels whose geometry, rotation,
    /// image, crop, or target screen resolution changed, and uploads completed textures within a
    /// strict per-frame upload budget.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_comic_panels(
        &mut self,
        window: &mut Window,
        document: &Document,
        doc_epoch: u64,
        viewport_bounds: Aabb,
        viewport_zoom: f32,
        display_scale: f32,
        zoom_settling: bool,
        modal_active: bool,
        interactive_preview: bool,
    ) -> bool {
        // Phase A: refresh comic grid / panel topology when doc_epoch changes or a modal mutates it.
        if modal_active || self.comic_topology_epoch != Some(doc_epoch) {
            self.live_comic_grids.clear();
            self.live_comic_panels.clear();
            for (id, object) in document.iter_objects() {
                let Some(Payload::ComicGrid(grid)) = document.payload_ref(object.payload()) else {
                    continue;
                };
                self.live_comic_grids.insert(id);
                let half_stroke = (grid.border_width * 0.5).max(0.0);
                let eval = grid.evaluate();
                for leaf in eval.leaves {
                    if leaf.image_asset.is_none() {
                        continue;
                    }
                    let poly = inset_poly(&leaf.polygon, half_stroke);
                    if poly.len() < 3 {
                        continue;
                    }
                    self.live_comic_panels.insert((id, leaf.node_id));
                }
            }
            self.has_any_comic_grid = !self.live_comic_grids.is_empty();
            self.comic_topology_epoch = (!modal_active).then_some(doc_epoch);

            let stale: Vec<ComicPanelKey> = self
                .comic_panels
                .keys()
                .copied()
                .filter(|key| !self.live_comic_panels.contains(key))
                .collect();
            for key in stale {
                self.comic_snapshot_dirty = true;
                if let Some(old) = self.comic_panels.remove(&key) {
                    let _ = window.drop_image(old.texture);
                }
            }
            self.comic_bakes.retain_live(&self.live_comic_panels);
        }

        // Phase B: upload ready bakes from background worker pool (bounded per frame).
        for done in self.comic_bakes.take_ready(MAX_COMIC_UPLOADS_PER_FRAME) {
            if !self.live_comic_panels.contains(&done.key) {
                continue;
            }
            if let Some(existing) = self.comic_panels.get(&done.key) {
                if existing.last_seq > done.seq {
                    continue;
                }
                if existing.content_fingerprint == done.content_fingerprint
                    && !existing.is_preview
                    && (done.is_preview || existing.baked_max_dim >= done.baked_max_dim)
                {
                    continue;
                }
            }
            let Some(texture) =
                upload_bgra_raw(done.padded_width, done.padded_height, done.padded_bgra)
            else {
                continue;
            };
            self.comic_snapshot_dirty = true;
            if let Some(old) = self.comic_panels.insert(
                done.key,
                ComicPanelBakeEntry {
                    content_fingerprint: done.content_fingerprint,
                    geometry_fingerprint: done.geometry_fingerprint,
                    baked_max_dim: done.baked_max_dim,
                    is_preview: done.is_preview,
                    geometry_stale: false,
                    last_seq: done.seq,
                    last_used_tick: self.comic_frame_tick,
                    texture,
                    aabb: done.aabb,
                },
            ) {
                let _ = window.drop_image(old.texture);
            }
        }

        // Phase C: fast exit if no Comic Grids exist in the document.
        if !self.has_any_comic_grid {
            return false;
        }

        // Phase D: inspect only Comic Grids near/within the current viewport.
        self.comic_frame_tick = self.comic_frame_tick.wrapping_add(1);
        let vw = (viewport_bounds.max.x - viewport_bounds.min.x).max(0.0);
        let vh = (viewport_bounds.max.y - viewport_bounds.min.y).max(0.0);
        let pad_x = (vw * 0.25).max(64.0);
        let pad_y = (vh * 0.25).max(64.0);
        let expanded_bounds = Aabb {
            min: Vec2::new(viewport_bounds.min.x - pad_x, viewport_bounds.min.y - pad_y),
            max: Vec2::new(viewport_bounds.max.x + pad_x, viewport_bounds.max.y + pad_y),
        };
        let visible_grids: Vec<ObjectId> = document
            .query_viewport(expanded_bounds)
            .into_iter()
            .filter(|id| self.live_comic_grids.contains(id))
            .collect();

        let zoom = viewport_zoom.max(0.05);
        let scale_factor = display_scale.clamp(1.0, 3.0);

        for id in visible_grids {
            let Some(object) = document.object(id) else {
                continue;
            };
            let Some(Payload::ComicGrid(grid)) = document.payload_ref(object.payload()) else {
                continue;
            };
            let half_stroke = (grid.border_width * 0.5).max(0.0);
            let obj_transform = object.transform();
            let rotation = obj_transform.rotation;
            let obj_sx = obj_transform.scale.x.abs().max(1e-3);
            let obj_sy = obj_transform.scale.y.abs().max(1e-3);
            let grid_center = (grid.width * 0.5, grid.height * 0.5);
            let radius = grid.corner_radius.max(0.0);
            let eval = grid.evaluate();

            for leaf in eval.leaves {
                let Some(asset) = leaf.image_asset else {
                    continue;
                };
                let poly = inset_poly(&leaf.polygon, half_stroke);
                if poly.len() < 3 {
                    continue;
                }
                let key = (id, leaf.node_id);
                // Axis-aligned rectangular panels are rendered directly on the GPU using the
                // already-uploaded source texture, so skip CPU baking whenever `self.gpu` is ready.
                if comic_panel_can_use_direct_gpu(&poly, obj_transform)
                    && self.gpu.contains_key(&asset)
                {
                    if let Some(old) = self.comic_panels.remove(&key) {
                        let _ = window.drop_image(old.texture);
                        self.comic_snapshot_dirty = true;
                    }
                    continue;
                }
                let geo_fp = comic_panel_geometry_fingerprint(
                    &poly,
                    grid.gap,
                    grid.border_width,
                    grid.width,
                    grid.height,
                    rotation,
                );
                let content_fp = comic_panel_fingerprint(
                    asset,
                    &poly,
                    grid.gap,
                    grid.border_width,
                    radius,
                    grid.width,
                    grid.height,
                    rotation,
                    leaf.content_offset,
                    leaf.content_scale,
                );

                let (rxmin, rymin, rxmax, rymax) =
                    comic_panel_rotated_aabb(&poly, grid_center, rotation);
                let raw_w = (rxmax - rxmin).max(1.0);
                let raw_h = (rymax - rymin).max(1.0);
                let physical_edge = (raw_w * obj_sx).max(raw_h * obj_sy) * zoom * scale_factor;
                let full_max_dim = comic_target_max_dim(physical_edge);
                let preview = interactive_preview && full_max_dim > COMIC_PREVIEW_MAX_DIM;
                let target_max_dim = if preview {
                    COMIC_PREVIEW_MAX_DIM
                } else {
                    full_max_dim
                };

                if let Some(entry) = self.comic_panels.get_mut(&key) {
                    entry.last_used_tick = self.comic_frame_tick;
                    let next_stale = entry.geometry_fingerprint != geo_fp;
                    if entry.geometry_stale != next_stale {
                        entry.geometry_stale = next_stale;
                        self.comic_snapshot_dirty = true;
                    }
                }

                if let Some(entry) = self.comic_panels.get(&key)
                    && entry.content_fingerprint == content_fp
                {
                    if !preview && !entry.is_preview && entry.baked_max_dim >= target_max_dim - 1e-3
                    {
                        continue;
                    }
                    if preview && entry.baked_max_dim >= target_max_dim - 1e-3 {
                        continue;
                    }
                    if zoom_settling && !preview {
                        continue;
                    }
                }

                let Some(decoded) = self.decode.get(asset) else {
                    continue;
                };
                let job_key = comic_job_key(content_fp, target_max_dim, preview);
                let priority = preview || !self.comic_panels.contains_key(&key);
                self.comic_bakes.submit(ComicBakeRequest {
                    key,
                    job_key,
                    seq: 0,
                    content_fingerprint: content_fp,
                    geometry_fingerprint: geo_fp,
                    baked_max_dim: target_max_dim,
                    is_preview: preview,
                    priority,
                    source_rgba: Arc::clone(&decoded.rgba),
                    src_w: decoded.width,
                    src_h: decoded.height,
                    poly,
                    grid_center,
                    rotation_radians: rotation,
                    content_offset: leaf.content_offset,
                    content_scale: leaf.content_scale,
                    max_dim: target_max_dim,
                    radius,
                });
            }
        }

        // Phase E: soft LRU eviction for off-screen cached textures when over budget.
        if self.comic_panels.len() > MAX_CACHED_COMIC_BAKES {
            let mut evictable: Vec<(ComicPanelKey, u64)> = self
                .comic_panels
                .iter()
                .filter(|(_, entry)| entry.last_used_tick != self.comic_frame_tick)
                .map(|(&key, entry)| (key, entry.last_used_tick))
                .collect();
            evictable.sort_by_key(|(_, tick)| *tick);
            for (key, _) in evictable {
                if self.comic_panels.len() <= MAX_CACHED_COMIC_BAKES {
                    break;
                }
                self.comic_snapshot_dirty = true;
                if let Some(old) = self.comic_panels.remove(&key) {
                    let _ = window.drop_image(old.texture);
                }
            }
        }

        self.comic_bakes.has_pending()
    }

    pub fn comic_panel_map(&mut self) -> Arc<HashMap<ComicPanelKey, BakedPanelImage>> {
        if self.comic_snapshot_dirty {
            let map: HashMap<ComicPanelKey, BakedPanelImage> = self
                .comic_panels
                .iter()
                .map(|(&key, entry)| {
                    (
                        key,
                        BakedPanelImage {
                            texture: Arc::clone(&entry.texture),
                            aabb: entry.aabb,
                            geometry_stale: entry.geometry_stale,
                        },
                    )
                })
                .collect();
            self.comic_panel_snapshot = Arc::new(map);
            self.comic_snapshot_dirty = false;
        }
        Arc::clone(&self.comic_panel_snapshot)
    }

    /// Schedules background CPU bakes for visible objects inside Clip Groups and uploads
    /// completed textures within a strict per-frame upload budget.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_clipped_objects(
        &mut self,
        window: &mut Window,
        document: &Document,
        doc_epoch: u64,
        viewport_bounds: Aabb,
        viewport_zoom: f32,
        zoom_settling: bool,
        modal_affects_geometry: bool,
        clip_mask_preview: Option<(ObjectId, &VectorPath)>,
        fallback_fill: CoreRgba,
        default_font_family: &str,
        extra_fonts: &'static [RasterTextFont],
        mut path_cache: Option<&mut PathGeometryCache>,
    ) -> bool {
        // Phase A: refresh clip topology only when doc_epoch changes.
        if self.clip_topology_epoch != Some(doc_epoch) {
            self.live_clip_objects.clear();
            for (id, object) in document.iter_objects() {
                if is_clip_mask_object(document, id) {
                    continue;
                }
                if !document
                    .payload_ref(object.payload())
                    .is_some_and(is_clip_bake_payload)
                {
                    continue;
                }
                if has_ancestor_clip_group(document, id) {
                    self.live_clip_objects.insert(id);
                }
            }
            self.has_any_clip_group = !self.live_clip_objects.is_empty();
            self.clip_topology_epoch = Some(doc_epoch);

            let stale: Vec<ObjectId> = self
                .clipped_objects
                .keys()
                .copied()
                .filter(|id| !self.live_clip_objects.contains(id))
                .collect();
            for id in stale {
                self.clip_snapshot_dirty = true;
                if let Some(old) = self.clipped_objects.remove(&id) {
                    drop_clip_entry_texture(window, old);
                }
            }
            self.clip_bakes.retain_live(&self.live_clip_objects);
        }

        // Phase B: upload ready bakes from background worker pool (bounded per frame).
        for done in self.clip_bakes.take_ready(MAX_CLIP_UPLOADS_PER_FRAME) {
            if !self.live_clip_objects.contains(&done.id) {
                continue;
            }
            if let Some(existing) = self.clipped_objects.get(&done.id) {
                if existing.last_seq > done.seq {
                    continue;
                }
                if existing.content_fingerprint == done.content_fingerprint
                    && !existing.is_preview
                    && (done.is_preview || existing.baked_scale >= done.baked_scale)
                {
                    continue;
                }
            }
            let content = match done.output {
                ClipBakeOutput::Image {
                    padded_width,
                    padded_height,
                    padded_bgra,
                    rel_aabb,
                    hit_mask,
                } => {
                    let Some(texture) = upload_bgra_raw(padded_width, padded_height, padded_bgra)
                    else {
                        continue;
                    };
                    BakedClipContent::Image {
                        texture,
                        rel_aabb,
                        hit_mask,
                    }
                }
                ClipBakeOutput::Empty => BakedClipContent::Empty,
            };
            self.clip_snapshot_dirty = true;
            if let Some(old) = self.clipped_objects.insert(
                done.id,
                ClipBakeEntry {
                    content_fingerprint: done.content_fingerprint,
                    baked_scale: done.baked_scale,
                    is_preview: done.is_preview,
                    last_seq: done.seq,
                    last_used_tick: self.clip_frame_tick,
                    content,
                },
            ) {
                drop_clip_entry_texture(window, old);
            }
        }

        // Phase C: fast exit if no clip groups exist in the document.
        if !self.has_any_clip_group {
            return false;
        }

        // Phase D: inspect only clipped objects near/within the current viewport.
        self.clip_frame_tick = self.clip_frame_tick.wrapping_add(1);
        let vw = (viewport_bounds.max.x - viewport_bounds.min.x).max(0.0);
        let vh = (viewport_bounds.max.y - viewport_bounds.min.y).max(0.0);
        let pad_x = (vw * 0.25).max(64.0);
        let pad_y = (vh * 0.25).max(64.0);
        let expanded_bounds = Aabb {
            min: Vec2::new(viewport_bounds.min.x - pad_x, viewport_bounds.min.y - pad_y),
            max: Vec2::new(viewport_bounds.max.x + pad_x, viewport_bounds.max.y + pad_y),
        };
        let visible_clipped: Vec<ObjectId> = document
            .query_viewport(expanded_bounds)
            .into_iter()
            .filter(|id| self.live_clip_objects.contains(id))
            .collect();

        let zoom_bucket = clip_zoom_bucket(viewport_zoom);
        let mut mask_world_cache: HashMap<ObjectId, PathData> = HashMap::new();

        for id in visible_clipped {
            if let Some(entry) = self.clipped_objects.get_mut(&id) {
                entry.last_used_tick = self.clip_frame_tick;
            }
            let Some(object) = document.object(id) else {
                continue;
            };
            let Some(payload) = document.payload_ref(object.payload()) else {
                continue;
            };
            let masks = ancestor_clip_masks_world_cached(
                document,
                id,
                clip_mask_preview,
                path_cache.as_deref_mut(),
                &mut mask_world_cache,
            );
            if masks.is_empty() {
                continue;
            }

            let obj_transform = object.transform();
            let neg_shift = Transform2D {
                translation: Vec2::new(-obj_transform.translation.x, -obj_transform.translation.y),
                ..Transform2D::IDENTITY
            }
            .to_affine(Vec2::ZERO);
            let rel_transform = Transform2D {
                translation: Vec2::ZERO,
                rotation: obj_transform.rotation,
                scale: obj_transform.scale,
            };

            let any_mask_preview = masks.iter().any(|(_, _, _, is_prev)| *is_prev);
            let preview = modal_affects_geometry || any_mask_preview;
            let rel_masks: Vec<PathData> = masks
                .iter()
                .map(|(_, _, world_path, _)| world_path.transformed(neg_shift))
                .collect();

            let decoded_dims = match payload {
                Payload::Image(img) => self.decode.get(img.asset).map(|d| (d.width, d.height)),
                _ => None,
            };
            let effective_scale =
                effective_clip_scale(payload, decoded_dims, zoom_bucket, rel_transform);
            let (target_scale, max_dim) = if preview {
                (effective_scale.min(2.0), 768.0)
            } else {
                (effective_scale, 2048.0)
            };

            let content_fp = clip_content_fingerprint(
                id,
                object.generation(),
                rel_transform,
                matches!(payload, Payload::Path(_)).then_some(fallback_fill),
                &rel_masks,
            );
            if let Some(entry) = self.clipped_objects.get(&id)
                && entry.content_fingerprint == content_fp
            {
                if !preview && !entry.is_preview && entry.baked_scale >= target_scale - 1e-3 {
                    continue;
                }
                if preview && entry.baked_scale >= target_scale - 1e-3 {
                    continue;
                }
                if zoom_settling && !preview {
                    continue;
                }
            }

            let Some(kind) =
                self.build_clip_raster_kind(document, payload, fallback_fill, default_font_family)
            else {
                continue;
            };

            let job_key = clip_job_key(content_fp, target_scale, preview);
            let priority = preview || !self.clipped_objects.contains_key(&id);
            self.clip_bakes.submit(ClipBakeRequest {
                id,
                job_key,
                seq: 0,
                content_fingerprint: content_fp,
                baked_scale: target_scale,
                is_preview: preview,
                priority,
                item: RasterItem {
                    transform: rel_transform,
                    kind,
                },
                rel_masks,
                target_scale,
                max_dim,
                extra_fonts,
            });
        }

        // Phase E: soft LRU eviction for off-screen cached textures when over budget.
        if self.clipped_objects.len() > MAX_CACHED_CLIP_BAKES {
            let mut evictable: Vec<(ObjectId, u64)> = self
                .clipped_objects
                .iter()
                .filter(|(_, entry)| entry.last_used_tick != self.clip_frame_tick)
                .map(|(&id, entry)| (id, entry.last_used_tick))
                .collect();
            evictable.sort_by_key(|(_, tick)| *tick);
            for (id, _) in evictable {
                if self.clipped_objects.len() <= MAX_CACHED_CLIP_BAKES {
                    break;
                }
                self.clip_snapshot_dirty = true;
                if let Some(old) = self.clipped_objects.remove(&id) {
                    drop_clip_entry_texture(window, old);
                }
            }
        }

        self.clip_bakes.has_pending()
    }

    pub fn clipped_object_map(&mut self) -> Arc<HashMap<ObjectId, BakedClipContent>> {
        if self.clip_snapshot_dirty {
            let map: HashMap<ObjectId, BakedClipContent> = self
                .clipped_objects
                .iter()
                .map(|(&id, entry)| (id, entry.content.clone()))
                .collect();
            self.clipped_object_snapshot = Arc::new(map);
            self.clip_snapshot_dirty = false;
        }
        Arc::clone(&self.clipped_object_snapshot)
    }

    fn build_clip_raster_kind(
        &self,
        document: &Document,
        payload: &Payload,
        fallback_fill: CoreRgba,
        default_font_family: &str,
    ) -> Option<RasterItemKind> {
        match payload {
            Payload::Image(image) => {
                let decoded = self.decode.get(image.asset)?;
                Some(RasterItemKind::Image {
                    width: image.width,
                    height: image.height,
                    bytes: Arc::from([]),
                    decoded: Some(decoded.clone()),
                    opacity: duckx_core::Image::clamp_opacity(image.opacity),
                })
            }
            Payload::Path(path) => Some(RasterItemKind::Path {
                path: path.clone(),
                fallback_fill,
            }),
            Payload::Svg(svg) => {
                let bytes = document.asset_bytes(svg.asset)?;
                Some(RasterItemKind::Svg {
                    width: svg.width,
                    height: svg.height,
                    bytes,
                    color: svg.color,
                    preserve_colors: svg.preserve_colors,
                })
            }
            Payload::Text(text) => Some(RasterItemKind::Text {
                text: text.clone(),
                default_font_family: default_font_family.to_string(),
            }),
            Payload::Line(line) => Some(RasterItemKind::Line(line.clone())),
            Payload::Draw(draw) => Some(RasterItemKind::Draw(draw.clone())),
            Payload::ComicGrid(grid) => {
                let mut sources = HashMap::new();
                let mut missing = false;
                grid.for_each_asset(&mut |asset| {
                    if sources.contains_key(&asset) {
                        return;
                    }
                    let Some(bytes) = document.asset_bytes(asset) else {
                        missing = true;
                        return;
                    };
                    let Some(decoded) = self.decode.get(asset) else {
                        missing = true;
                        return;
                    };
                    sources.insert(
                        asset,
                        ComicRasterSource {
                            bytes,
                            decoded: Some(decoded.clone()),
                        },
                    );
                });
                if missing {
                    return None;
                }
                Some(RasterItemKind::ComicGrid {
                    grid: grid.clone(),
                    sources,
                })
            }
            _ => None,
        }
    }

    /// Texture for `rotation_degrees` (clockwise, screen space). Zero uses the
    /// full decode. Other angles reuse a baked frame keyed by whole degrees.
    pub fn frame(
        &mut self,
        window: &mut Window,
        asset: AssetId,
        rotation_degrees: f32,
    ) -> Option<Arc<RenderImage>> {
        let bucket = rotation_bucket(rotation_degrees);
        if bucket == 0 {
            return self.gpu.get(&asset).cloned();
        }
        let key = (asset, bucket);
        if let Some(image) = self.spun.get(&key) {
            return Some(Arc::clone(image));
        }
        let decoded = self.decode.get(asset)?.clone();
        let image = spun_frame(&decoded, bucket)?;
        self.remember_spin(window, key, Arc::clone(&image));
        Some(image)
    }

    fn drop_stale(&mut self, window: &mut Window, live: &HashSet<AssetId>) {
        let stale: Vec<AssetId> = self
            .gpu
            .keys()
            .copied()
            .filter(|id| !live.contains(id))
            .collect();
        for id in stale {
            if let Some(image) = self.gpu.remove(&id) {
                let _ = window.drop_image(image);
            }
            let spun_keys: Vec<(AssetId, i32)> = self
                .spun
                .keys()
                .copied()
                .filter(|(asset, _)| *asset == id)
                .collect();
            for key in spun_keys {
                if let Some(image) = self.spun.remove(&key) {
                    let _ = window.drop_image(image);
                }
                self.spin_order.retain(|stored| *stored != key);
            }
        }
        self.metadata.retain(|id, _| live.contains(id));
        let prev_masks = self.hit_masks.len();
        self.hit_masks.retain(|id, _| live.contains(id));
        if self.hit_masks.len() != prev_masks {
            self.hit_mask_snapshot_dirty = true;
        }
        self.decode.retain_live(live);
    }

    fn remember_spin(&mut self, window: &mut Window, key: (AssetId, i32), image: Arc<RenderImage>) {
        while self.spin_order.len() >= SPIN_LIMIT {
            let old = self.spin_order.remove(0);
            if let Some(image) = self.spun.remove(&old) {
                let _ = window.drop_image(image);
            }
        }
        self.spin_order.push(key);
        self.spun.insert(key, image);
    }
}

impl Default for ImageGallery {
    fn default() -> Self {
        Self::new()
    }
}

pub fn is_image_path(path: &Path) -> bool {
    duckx_core::is_supported_image_path(path)
}

pub fn image_label(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "Image".to_string())
}

fn rotation_bucket(degrees: f32) -> i32 {
    if !degrees.is_finite() {
        return 0;
    }
    let mut bucket = degrees.rem_euclid(360.0).round() as i32;
    if bucket >= 360 {
        bucket = 0;
    }
    bucket
}

fn spun_frame(decoded: &DecodedImage, degrees: i32) -> Option<Arc<RenderImage>> {
    let (width, height, rgba) =
        fit_edge_rgba(&decoded.rgba, decoded.width, decoded.height, SPIN_EDGE);
    let (width, height, rgba) = rotate_rgba(&rgba, width, height, degrees as f32);
    upload_rgba(width, height, &rgba)
}

fn fit_edge_rgba(rgba: &[u8], width: u32, height: u32, max_edge: u32) -> (u32, u32, Vec<u8>) {
    let edge = width.max(height);
    if edge <= max_edge || width == 0 || height == 0 {
        return (width, height, rgba.to_vec());
    }
    let scale = max_edge as f32 / edge as f32;
    let next_w = ((width as f32) * scale).round().max(1.0) as u32;
    let next_h = ((height as f32) * scale).round().max(1.0) as u32;
    let mut out = vec![0u8; (next_w as usize) * (next_h as usize) * 4];
    for y in 0..next_h {
        let sy = ((y as f32 + 0.5) * height as f32 / next_h as f32)
            .floor()
            .clamp(0.0, height.saturating_sub(1) as f32) as u32;
        for x in 0..next_w {
            let sx = ((x as f32 + 0.5) * width as f32 / next_w as f32)
                .floor()
                .clamp(0.0, width.saturating_sub(1) as f32) as u32;
            let src = ((sy * width + sx) * 4) as usize;
            let dst = ((y * next_w + x) * 4) as usize;
            out[dst..dst + 4].copy_from_slice(&rgba[src..src + 4]);
        }
    }
    (next_w, next_h, out)
}

/// Clockwise screen rotation. Samples with the inverse of the selection overlay's matrix.
fn rotate_rgba(src: &[u8], width: u32, height: u32, degrees: f32) -> (u32, u32, Vec<u8>) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let src_w = width.max(1) as f32;
    let src_h = height.max(1) as f32;
    let out_w = (src_w * cos.abs() + src_h * sin.abs()).ceil().max(1.0) as u32;
    let out_h = (src_w * sin.abs() + src_h * cos.abs()).ceil().max(1.0) as u32;
    let mut dst = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    let cx = (src_w - 1.0) * 0.5;
    let cy = (src_h - 1.0) * 0.5;
    let ocx = (out_w as f32 - 1.0) * 0.5;
    let ocy = (out_h as f32 - 1.0) * 0.5;
    for y in 0..out_h {
        for x in 0..out_w {
            let dx = x as f32 - ocx;
            let dy = y as f32 - ocy;
            let sx = dx * cos + dy * sin + cx;
            let sy = -dx * sin + dy * cos + cy;
            if sx < -0.5 || sy < -0.5 || sx > src_w - 0.5 || sy > src_h - 0.5 {
                continue;
            }
            let ix = sx.round().clamp(0.0, src_w - 1.0) as u32;
            let iy = sy.round().clamp(0.0, src_h - 1.0) as u32;
            let from = ((iy * width.max(1) + ix) * 4) as usize;
            let to = ((y * out_w + x) * 4) as usize;
            if from + 4 <= src.len() {
                dst[to..to + 4].copy_from_slice(&src[from..from + 4]);
            }
        }
    }
    (out_w, out_h, dst)
}

fn drop_clip_entry_texture(window: &mut Window, entry: ClipBakeEntry) {
    if let BakedClipContent::Image { texture, .. } = entry.content {
        let _ = window.drop_image(texture);
    }
}

fn is_clip_bake_payload(payload: &Payload) -> bool {
    matches!(
        payload,
        Payload::Image(_)
            | Payload::Path(_)
            | Payload::Svg(_)
            | Payload::Text(_)
            | Payload::Line(_)
            | Payload::Draw(_)
            | Payload::ComicGrid(_)
    )
}

fn clip_content_fingerprint(
    id: ObjectId,
    generation: u64,
    rel_transform: Transform2D,
    fallback_fill: Option<CoreRgba>,
    rel_masks: &[PathData],
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    1_u64.hash(&mut hasher);
    id.index().hash(&mut hasher);
    id.generation().hash(&mut hasher);
    generation.hash(&mut hasher);
    rel_transform.rotation.to_bits().hash(&mut hasher);
    rel_transform.scale.x.to_bits().hash(&mut hasher);
    rel_transform.scale.y.to_bits().hash(&mut hasher);
    if let Some(fill) = fallback_fill {
        fill.r.to_bits().hash(&mut hasher);
        fill.g.to_bits().hash(&mut hasher);
        fill.b.to_bits().hash(&mut hasher);
        fill.a.to_bits().hash(&mut hasher);
    }
    for mask in rel_masks {
        match mask.fill_rule {
            FillRule::EvenOdd => 0_u8.hash(&mut hasher),
            FillRule::NonZero => 1_u8.hash(&mut hasher),
        }
        mask.subpaths.len().hash(&mut hasher);
        for sp in &mask.subpaths {
            sp.closed.hash(&mut hasher);
            sp.points.len().hash(&mut hasher);
            for pt in &sp.points {
                ((pt.anchor.x * 16.0).round() as i64).hash(&mut hasher);
                ((pt.anchor.y * 16.0).round() as i64).hash(&mut hasher);
                if let Some(h) = pt.handle_in {
                    1_u8.hash(&mut hasher);
                    ((h.x * 16.0).round() as i64).hash(&mut hasher);
                    ((h.y * 16.0).round() as i64).hash(&mut hasher);
                } else {
                    0_u8.hash(&mut hasher);
                }
                if let Some(h) = pt.handle_out {
                    1_u8.hash(&mut hasher);
                    ((h.x * 16.0).round() as i64).hash(&mut hasher);
                    ((h.y * 16.0).round() as i64).hash(&mut hasher);
                } else {
                    0_u8.hash(&mut hasher);
                }
            }
        }
    }
    hasher.finish()
}

fn clip_job_key(content_fp: u64, target_scale: f32, preview: bool) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    content_fp.hash(&mut hasher);
    ((target_scale * 64.0).round() as u32).hash(&mut hasher);
    preview.hash(&mut hasher);
    hasher.finish()
}

pub(crate) fn rgba_into_bgra(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    duckx_render::rgba_to_gpu_bgra(width, height, rgba)
}

/// Uploads a pre-swizzled BGRA buffer verbatim without adding edge-clamp padding.
pub(crate) fn upload_bgra_raw(width: u32, height: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 || bgra.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let buffer = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(
        SmallVec::<[ImageFrame; 1]>::from_elem(ImageFrame::new(buffer), 1),
    )))
}

/// Uploads a BGRA buffer with a 1px edge-clamped border so GPUI's shared-atlas
/// bilinear sampler cannot bleed `(0, 0, 0, 0)` or neighboring tiles into edges.
pub(crate) fn upload_bgra(width: u32, height: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let (pw, ph, padded) = duckx_render::pad_bgra_edge_clamp(width, height, &bgra)?;
    upload_bgra_raw(pw, ph, padded)
}

/// Returns the edge-clamp padding (in texels per side) present on `image`.
pub(crate) fn gpu_image_edge_pad(image: &RenderImage) -> u32 {
    let sz = image.size(0);
    let max_padded =
        (duckx_render::MAX_PADDED_GPU_EDGE + duckx_render::GPU_IMAGE_EDGE_PAD * 2) as i32;
    if sz.width.0 >= 3 && sz.height.0 >= 3 && sz.width.0 <= max_padded && sz.height.0 <= max_padded
    {
        duckx_render::GPU_IMAGE_EDGE_PAD
    } else {
        0
    }
}

pub(crate) fn upload_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Arc<RenderImage>> {
    let bgra = rgba_into_bgra(width, height, rgba)?;
    upload_bgra(width, height, bgra)
}

#[allow(clippy::too_many_arguments)]
fn comic_panel_fingerprint(
    asset: AssetId,
    poly: &[(f32, f32)],
    gap: f32,
    border: f32,
    radius: f32,
    grid_w: f32,
    grid_h: f32,
    rotation_rad: f32,
    content_offset: (f32, f32),
    content_scale: f32,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // Salt `3`: viewport-aware async Coverage::AntiAliased Comic bake.
    3_u64.hash(&mut hasher);
    asset.as_bytes().hash(&mut hasher);
    ((gap * 10.0).round() as i32).hash(&mut hasher);
    ((border * 10.0).round() as i32).hash(&mut hasher);
    ((radius * 10.0).round() as i32).hash(&mut hasher);
    ((grid_w * 10.0).round() as i32).hash(&mut hasher);
    ((grid_h * 10.0).round() as i32).hash(&mut hasher);
    ((rotation_rad.to_degrees().rem_euclid(360.0) * 2.0).round() as i32).hash(&mut hasher);
    ((content_offset.0 * 10.0).round() as i32).hash(&mut hasher);
    ((content_offset.1 * 10.0).round() as i32).hash(&mut hasher);
    ((content_scale * 100.0).round() as i32).hash(&mut hasher);
    for &(x, y) in poly {
        ((x * 10.0).round() as i32).hash(&mut hasher);
        ((y * 10.0).round() as i32).hash(&mut hasher);
    }
    hasher.finish()
}

fn comic_panel_geometry_fingerprint(
    poly: &[(f32, f32)],
    gap: f32,
    border: f32,
    grid_w: f32,
    grid_h: f32,
    rotation_rad: f32,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    1_u64.hash(&mut hasher);
    ((gap * 10.0).round() as i32).hash(&mut hasher);
    ((border * 10.0).round() as i32).hash(&mut hasher);
    ((grid_w * 10.0).round() as i32).hash(&mut hasher);
    ((grid_h * 10.0).round() as i32).hash(&mut hasher);
    ((rotation_rad.to_degrees().rem_euclid(360.0) * 2.0).round() as i32).hash(&mut hasher);
    for &(x, y) in poly {
        ((x * 10.0).round() as i32).hash(&mut hasher);
        ((y * 10.0).round() as i32).hash(&mut hasher);
    }
    hasher.finish()
}

fn comic_job_key(content_fp: u64, target_max_dim: f32, preview: bool) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    content_fp.hash(&mut hasher);
    (target_max_dim.round() as u32).hash(&mut hasher);
    preview.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clockwise_quarter_turn_moves_the_top_edge_toward_the_right() {
        // 2×2: top-left red, top-right green.
        let src = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let (_, _, rotated) = rotate_rgba(&src, 2, 2, 90.0);
        let right = &rotated[4..8];
        assert_eq!(right, &[255, 0, 0, 255]);
    }

    #[test]
    fn comic_panel_fingerprint_is_stable_and_changes_with_job_resolution_and_vertices() {
        let asset = AssetId::from_digest([7; 32]);
        let poly = [(0.0_f32, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let a = comic_panel_fingerprint(
            asset,
            &poly,
            4.0,
            2.0,
            8.0,
            100.0,
            80.0,
            0.0,
            (0.0, 0.0),
            1.0,
        );
        let b = comic_panel_fingerprint(
            asset,
            &poly,
            4.0,
            2.0,
            8.0,
            100.0,
            80.0,
            0.0,
            (0.0, 0.0),
            1.0,
        );
        assert_eq!(a, b);
        assert_ne!(
            comic_job_key(a, 512.0, true),
            comic_job_key(a, 1024.0, false)
        );
        let geo_a = comic_panel_geometry_fingerprint(&poly, 4.0, 2.0, 100.0, 80.0, 0.0);
        let content_scaled = comic_panel_fingerprint(
            asset,
            &poly,
            4.0,
            2.0,
            8.0,
            100.0,
            80.0,
            0.0,
            (5.0, -3.0),
            1.5,
        );
        assert_ne!(a, content_scaled);

        let mut moved = poly;
        moved[0].0 += 0.2;
        let shifted = comic_panel_fingerprint(
            asset,
            &moved,
            4.0,
            2.0,
            8.0,
            100.0,
            80.0,
            0.0,
            (0.0, 0.0),
            1.0,
        );
        assert_ne!(a, shifted);
        let geo_shifted = comic_panel_geometry_fingerprint(&moved, 4.0, 2.0, 100.0, 80.0, 0.0);
        assert_ne!(geo_a, geo_shifted);
    }

    #[test]
    fn upload_bgra_pads_small_images_and_reports_edge_pad() {
        let bgra = vec![255u8; 70 * 68 * 4];
        let uploaded = upload_bgra(70, 68, bgra).expect("upload 70x68");
        assert_eq!(
            uploaded.size(0),
            gpui::size(gpui::DevicePixels(72), gpui::DevicePixels(70))
        );
        assert_eq!(
            gpu_image_edge_pad(&uploaded),
            duckx_render::GPU_IMAGE_EDGE_PAD
        );

        let raw_1x1 = upload_bgra_raw(1, 1, vec![0, 0, 0, 0]).expect("raw 1x1");
        assert_eq!(gpu_image_edge_pad(&raw_1x1), 0);
    }
}
