//! Clip-mask projection, geometry caching, and async background baking.
//!
//! Centralizes clip-group membership checks, mask outline resolution, zoom-scale
//! policy, and the bounded [`ClipBakePool`] worker pool so clipping mask
//! strategies stay decoupled from the main canvas projector and UI render thread.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use duckx_core::{
    Document, ObjectId, PathData, Payload, Session, Transform2D, Vec2, VectorPath, Viewport,
    clip_mask_id, is_clip_group,
};
use duckx_render::{
    PathGeometryCache, RasterItem, RasterTextFont, pad_bgra_edge_clamp,
    rasterize_items_masked_rgba, rgba_to_gpu_bgra,
};
use gpui::{point, px, size};
use gpui_duckx::{CanvasHitMask, CanvasOutline};

use crate::project::{PlacedBox, geometry_outline, resolved_path_outline};

/// Returns `true` when `id` acts as the clip mask child of an enclosing clip group.
pub(crate) fn is_clip_mask_object(document: &Document, id: ObjectId) -> bool {
    document
        .object(id)
        .and_then(|o| o.parent())
        .is_some_and(|parent| {
            is_clip_group(document, parent) && clip_mask_id(document, parent) == Some(id)
        })
}

/// Returns `true` when `object_id` has at least one enclosing Clip Group ancestor.
pub(crate) fn has_ancestor_clip_group(document: &Document, object_id: ObjectId) -> bool {
    let mut parent = document.object(object_id).and_then(|o| o.parent());
    while let Some(group_id) = parent {
        if is_clip_group(document, group_id) && clip_mask_id(document, group_id).is_some() {
            return true;
        }
        parent = document.object(group_id).and_then(|o| o.parent());
    }
    false
}

/// Places a Clip Group world-relative bake (`rel_aabb` relative to `translation`).
pub(crate) fn place_clipped_world_bake(
    viewport: Viewport,
    translation: Vec2,
    rel_aabb: (f32, f32, f32, f32),
) -> PlacedBox {
    let p0 = viewport.world_to_screen(Vec2::new(
        rel_aabb.0 + translation.x,
        rel_aabb.1 + translation.y,
    ));
    let p1 = viewport.world_to_screen(Vec2::new(
        rel_aabb.2 + translation.x,
        rel_aabb.3 + translation.y,
    ));
    let min_x = p0.x.min(p1.x);
    let min_y = p0.y.min(p1.y);
    let max_x = p0.x.max(p1.x);
    let max_y = p0.y.max(p1.y);
    PlacedBox {
        origin: point(px(min_x), px(min_y)),
        size: size(px((max_x - min_x).max(1.0)), px((max_y - min_y).max(1.0))),
        // Rotation is baked into the texture (same convention as Comic panels).
        rotation_degrees: 0.0,
    }
}

/// Power-of-two resolution bucket used when baking clipped textures at `viewport_zoom`.
pub(crate) fn clip_zoom_bucket(viewport_zoom: f32) -> f32 {
    2.0_f32
        .powf((viewport_zoom * 2.0).clamp(1.0, 16.0).log2().ceil())
        .clamp(1.0, 16.0)
}

/// Caps rasterization scale for bitmap images to their native pixel density (with a 2x floor
/// so low-res images keep smooth vector mask edges) while preserving `zoom_bucket` for vectors.
pub(crate) fn effective_clip_scale(
    payload: &Payload,
    decoded_dims: Option<(u32, u32)>,
    zoom_bucket: f32,
    rel_transform: Transform2D,
) -> f32 {
    if let Payload::Image(image) = payload
        && let Some((dw, dh)) = decoded_dims
        && dw > 0
        && dh > 0
    {
        let w = (image.width * rel_transform.scale.x.abs()).max(1e-3);
        let h = (image.height * rel_transform.scale.y.abs()).max(1e-3);
        let native_scale = (dw as f32 / w).max(dh as f32 / h).clamp(2.0, 16.0);
        return zoom_bucket.min(native_scale);
    }
    zoom_bucket
}

/// Collects outermost-first world-space clip mask geometries for `object_id`.
///
/// Each entry is `(mask_id, mask_generation, world_path, is_preview)`.
#[allow(dead_code)]
pub(crate) fn ancestor_clip_masks_world(
    document: &Document,
    object_id: ObjectId,
    preview: Option<(ObjectId, &VectorPath)>,
) -> Vec<(ObjectId, u64, PathData, bool)> {
    let mut world_cache = HashMap::new();
    ancestor_clip_masks_world_cached(document, object_id, preview, None, &mut world_cache)
}

/// Collects outermost-first world-space clip mask geometries for `object_id`, reusing
/// [`PathGeometryCache`] and a per-frame `world_cache` across siblings in the same group.
pub(crate) fn ancestor_clip_masks_world_cached(
    document: &Document,
    object_id: ObjectId,
    preview: Option<(ObjectId, &VectorPath)>,
    mut path_cache: Option<&mut PathGeometryCache>,
    world_cache: &mut HashMap<ObjectId, PathData>,
) -> Vec<(ObjectId, u64, PathData, bool)> {
    let mut masks = Vec::new();
    let mut parent = document
        .object(object_id)
        .and_then(|object| object.parent());
    while let Some(group_id) = parent {
        if is_clip_group(document, group_id)
            && let Some(mask_id) = clip_mask_id(document, group_id)
            && let Some(mask_object) = document.object(mask_id)
            && let Some(Payload::Path(path)) = document.object_payload_ref(mask_id)
        {
            let transform = mask_object.transform();
            let (world_path, is_preview) = if let Some((preview_id, preview_path)) = preview
                && preview_id == mask_id
            {
                let geom = preview_path.resolved_geometry(transform.scale);
                let affine = transform.to_affine(preview_path.size());
                (geom.as_ref().transformed(affine), true)
            } else if let Some(cached_world) = world_cache.get(&mask_id) {
                (cached_world.clone(), false)
            } else {
                let cached_local = path_cache
                    .as_deref_mut()
                    .and_then(|cache| cache.resolved_geometry(document, mask_id));
                let affine = transform.to_affine(path.size());
                let world_path = match cached_local {
                    Some(geom) => geom.as_ref().transformed(affine),
                    None => path
                        .resolved_geometry(transform.scale)
                        .as_ref()
                        .transformed(affine),
                };
                world_cache.insert(mask_id, world_path.clone());
                (world_path, false)
            };
            masks.push((mask_id, mask_object.generation(), world_path, is_preview));
        }
        parent = document.object(group_id).and_then(|object| object.parent());
    }
    masks.reverse();
    masks
}

/// Collects screen-space outlines of all active ancestor clip masks around `object_id`.
pub(crate) fn clip_mask_outlines(
    session: &Session,
    viewport: Viewport,
    object_id: ObjectId,
    preview: Option<(ObjectId, &VectorPath)>,
    mut path_cache: Option<&mut PathGeometryCache>,
) -> Vec<CanvasOutline> {
    let document = session.document();
    let mut masks = Vec::new();
    let mut parent = document
        .object(object_id)
        .and_then(|object| object.parent());
    while let Some(group_id) = parent {
        if is_clip_group(document, group_id)
            && let Some(mask_id) = clip_mask_id(document, group_id)
            && let Some(mask_object) = document.object(mask_id)
            && let Some(Payload::Path(path)) = document.object_payload_ref(mask_id)
        {
            let transform = mask_object.transform();
            let outline = if let Some((preview_id, preview_path)) = preview
                && preview_id == mask_id
            {
                let geom = preview_path.resolved_geometry(transform.scale);
                geometry_outline(
                    viewport,
                    transform,
                    geom.as_ref(),
                    preview_path.stroke_cap,
                    preview_path.stroke_join,
                    preview_path.stroke_miter_limit,
                    preview_path.size(),
                )
            } else if let Some(geom) = path_cache
                .as_deref_mut()
                .and_then(|cache| cache.resolved_geometry(document, mask_id))
            {
                geometry_outline(
                    viewport,
                    transform,
                    geom.as_ref(),
                    path.stroke_cap,
                    path.stroke_join,
                    path.stroke_miter_limit,
                    path.size(),
                )
            } else {
                resolved_path_outline(viewport, transform, path, path.size())
            };
            masks.push(outline);
        }
        parent = document.object(group_id).and_then(|object| object.parent());
    }
    masks.reverse();
    masks
}

/// Input job submitted to [`ClipBakePool`].
pub(crate) struct ClipBakeRequest {
    pub id: ObjectId,
    pub job_key: u64,
    pub seq: u64,
    pub content_fingerprint: u64,
    pub baked_scale: f32,
    pub is_preview: bool,
    pub priority: bool,
    pub item: RasterItem,
    pub rel_masks: Vec<PathData>,
    pub target_scale: f32,
    pub max_dim: f32,
    pub extra_fonts: &'static [RasterTextFont],
}

/// Pre-swizzled, edge-padded raster output produced on a background worker thread.
pub(crate) enum ClipBakeOutput {
    Image {
        padded_width: u32,
        padded_height: u32,
        padded_bgra: Vec<u8>,
        rel_aabb: (f32, f32, f32, f32),
        hit_mask: Option<CanvasHitMask>,
    },
    Empty,
}

/// Completed bake ready for bounded GPU texture upload on the UI thread.
pub(crate) struct CompletedClipBake {
    pub id: ObjectId,
    pub job_key: u64,
    pub seq: u64,
    pub content_fingerprint: u64,
    pub baked_scale: f32,
    pub is_preview: bool,
    pub output: ClipBakeOutput,
}

enum ClipBakeEvent {
    Completed(CompletedClipBake),
    Failed { id: ObjectId, job_key: u64 },
    Skipped { id: ObjectId, job_key: u64 },
}

#[derive(Default)]
struct ClipBakeQueueState {
    queue: VecDeque<ClipBakeRequest>,
    latest_keys: HashMap<ObjectId, u64>,
    shutdown: bool,
}

/// Bounded background worker pool that rasterizes, swizzles, edge-pads, and hit-masks
/// Clip Group objects off the UI thread with per-object latest-wins coalescing.
pub(crate) struct ClipBakePool {
    pending: HashMap<ObjectId, u64>,
    ready: HashMap<ObjectId, CompletedClipBake>,
    next_seq: u64,
    shared: Arc<(Mutex<ClipBakeQueueState>, Condvar)>,
    rx: Receiver<ClipBakeEvent>,
    tx: Sender<ClipBakeEvent>,
    workers: Vec<JoinHandle<()>>,
}

impl Default for ClipBakePool {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipBakePool {
    pub(crate) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            pending: HashMap::new(),
            ready: HashMap::new(),
            next_seq: 0,
            shared: Arc::new((Mutex::new(ClipBakeQueueState::default()), Condvar::new())),
            rx,
            tx,
            workers: Vec::new(),
        }
    }

    fn ensure_workers(&mut self) {
        if !self.workers.is_empty() {
            return;
        }
        let count = std::thread::available_parallelism()
            .map(|n| (n.get() / 2).clamp(1, 2))
            .unwrap_or(1);
        self.workers.reserve(count);
        for idx in 0..count {
            let shared = Arc::clone(&self.shared);
            let tx = self.tx.clone();
            let handle = std::thread::Builder::new()
                .name(format!("duckx-clip-bake-{idx}"))
                .spawn(move || clip_bake_worker_loop(&shared, &tx))
                .expect("spawn clip bake worker");
            self.workers.push(handle);
        }
    }

    /// Enqueues `req`, coalescing any stale queued job for the same `req.id`.
    pub(crate) fn submit(&mut self, mut req: ClipBakeRequest) {
        if self.pending.get(&req.id) == Some(&req.job_key) {
            return;
        }
        if self
            .ready
            .get(&req.id)
            .is_some_and(|done| done.job_key == req.job_key)
        {
            return;
        }
        self.ensure_workers();
        self.next_seq = self.next_seq.wrapping_add(1);
        req.seq = self.next_seq;
        let id = req.id;
        let job_key = req.job_key;
        let priority = req.priority;
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.queue.retain(|existing| existing.id != id);
            state.latest_keys.insert(id, job_key);
            if priority {
                state.queue.push_front(req);
            } else {
                state.queue.push_back(req);
            }
            cvar.notify_one();
        }
        self.pending.insert(id, job_key);
    }

    /// Drains all completed/failed/skipped worker events without blocking.
    pub(crate) fn drain_events(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                ClipBakeEvent::Completed(done) => {
                    if self.pending.get(&done.id) == Some(&done.job_key) {
                        self.pending.remove(&done.id);
                    }
                    let is_newer_than_ready = self
                        .ready
                        .get(&done.id)
                        .is_none_or(|existing| done.seq > existing.seq);
                    if is_newer_than_ready {
                        self.ready.insert(done.id, done);
                    }
                }
                ClipBakeEvent::Failed { id, job_key } | ClipBakeEvent::Skipped { id, job_key } => {
                    if self.pending.get(&id) == Some(&job_key) {
                        self.pending.remove(&id);
                    }
                }
            }
        }
    }

    /// Drains worker events and returns up to `max_count` ready bakes for GPU upload.
    pub(crate) fn take_ready(&mut self, max_count: usize) -> Vec<CompletedClipBake> {
        self.drain_events();
        if max_count == 0 || self.ready.is_empty() {
            return Vec::new();
        }
        let keys: Vec<ObjectId> = self.ready.keys().copied().take(max_count).collect();
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(done) = self.ready.remove(&key) {
                out.push(done);
            }
        }
        out
    }

    /// Drops queued, pending, and ready jobs for objects no longer in `live`.
    pub(crate) fn retain_live(&mut self, live: &HashSet<ObjectId>) {
        self.pending.retain(|id, _| live.contains(id));
        self.ready.retain(|id, _| live.contains(id));
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.queue.retain(|req| live.contains(&req.id));
            state.latest_keys.retain(|id, _| live.contains(id));
        }
    }

    /// Clears all queued, pending, and ready jobs (for example on document replacement).
    pub(crate) fn clear_pending(&mut self) {
        self.pending.clear();
        self.ready.clear();
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.queue.clear();
            state.latest_keys.clear();
        }
    }

    /// Returns `true` while any bake job is queued, running, or waiting for GPU upload.
    pub(crate) fn has_pending(&self) -> bool {
        !self.pending.is_empty() || !self.ready.is_empty()
    }
}

impl Drop for ClipBakePool {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            state.queue.clear();
            state.latest_keys.clear();
            cvar.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

fn clip_bake_worker_loop(
    shared: &Arc<(Mutex<ClipBakeQueueState>, Condvar)>,
    tx: &Sender<ClipBakeEvent>,
) {
    let (lock, cvar) = &**shared;
    loop {
        let req = {
            let Ok(mut state) = lock.lock() else {
                return;
            };
            loop {
                if state.shutdown {
                    return;
                }
                if let Some(req) = state.queue.pop_front() {
                    if state.latest_keys.get(&req.id) != Some(&req.job_key) {
                        let _ = tx.send(ClipBakeEvent::Skipped {
                            id: req.id,
                            job_key: req.job_key,
                        });
                        continue;
                    }
                    break req;
                }
                state = match cvar.wait(state) {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
            }
        };

        let event = execute_clip_bake_request(req);
        let _ = tx.send(event);
    }
}

fn execute_clip_bake_request(req: ClipBakeRequest) -> ClipBakeEvent {
    let id = req.id;
    let job_key = req.job_key;
    match rasterize_items_masked_rgba(
        &[req.item],
        &req.rel_masks,
        req.target_scale,
        req.max_dim,
        req.extra_fonts,
    ) {
        Ok(Some(baked)) => {
            let Some(bgra) = rgba_to_gpu_bgra(baked.width, baked.height, &baked.rgba) else {
                return ClipBakeEvent::Failed { id, job_key };
            };
            let hit_mask = CanvasHitMask::from_bgra_alpha(baked.width, baked.height, &bgra, 256, 8);
            let Some((padded_width, padded_height, padded_bgra)) =
                pad_bgra_edge_clamp(baked.width, baked.height, &bgra)
            else {
                return ClipBakeEvent::Failed { id, job_key };
            };
            ClipBakeEvent::Completed(CompletedClipBake {
                id,
                job_key,
                seq: req.seq,
                content_fingerprint: req.content_fingerprint,
                baked_scale: req.baked_scale,
                is_preview: req.is_preview,
                output: ClipBakeOutput::Image {
                    padded_width,
                    padded_height,
                    padded_bgra,
                    rel_aabb: baked.aabb,
                    hit_mask,
                },
            })
        }
        Ok(None) => ClipBakeEvent::Completed(CompletedClipBake {
            id,
            job_key,
            seq: req.seq,
            content_fingerprint: req.content_fingerprint,
            baked_scale: req.baked_scale,
            is_preview: req.is_preview,
            output: ClipBakeOutput::Empty,
        }),
        Err(_) => ClipBakeEvent::Failed { id, job_key },
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use duckx_core::{AssetId, Image as CoreImage, Rgba, VectorPath};
    use duckx_render::RasterItemKind;

    use super::*;

    #[test]
    fn effective_clip_scale_caps_images_to_native_resolution_with_floor() {
        let img_payload = Payload::Image(CoreImage {
            asset: AssetId::from_digest([1; 32]),
            width: 400.0,
            height: 200.0,
            pip_state: None,
            url: None,
            opacity: 1.0,
        });
        // Native scale = max(1200/400, 600/200) = 3.0 -> zooming to 8x caps at 3.0.
        let capped =
            effective_clip_scale(&img_payload, Some((1200, 600)), 8.0, Transform2D::IDENTITY);
        assert!((capped - 3.0).abs() < 1e-4);

        // Low-res image (100x50 over 400x200 -> 0.25) clamps to floor of 2.0 for crisp mask AA.
        let floored =
            effective_clip_scale(&img_payload, Some((100, 50)), 8.0, Transform2D::IDENTITY);
        assert!((floored - 2.0).abs() < 1e-4);

        // Vector paths always preserve the full zoom bucket.
        let path_payload = Payload::Path(VectorPath::rectangle(100.0, 100.0, 0.0));
        let vector_scale = effective_clip_scale(&path_payload, None, 8.0, Transform2D::IDENTITY);
        assert!((vector_scale - 8.0).abs() < 1e-4);
    }

    #[test]
    fn clip_bake_pool_executes_and_coalesces_stale_jobs() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let duckx_core::OpResult::Done(id) = session.exec(duckx_core::AddObject {
            name: "rect".into(),
            object: duckx_core::NewObject::Path(VectorPath::rectangle(100.0, 100.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };

        let mut rect = VectorPath::rectangle(100.0, 100.0, 0.0);
        rect.fill = Some(duckx_core::Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)));
        let mask_path = VectorPath::rectangle(40.0, 40.0, 0.0).geometry;

        let mut pool = ClipBakePool::new();
        // Submit stale job 10 then newer job 20 for the same ObjectId before completion.
        pool.submit(ClipBakeRequest {
            id,
            job_key: 10,
            seq: 0,
            content_fingerprint: 1,
            baked_scale: 1.0,
            is_preview: true,
            priority: false,
            item: RasterItem {
                transform: Transform2D::IDENTITY,
                kind: RasterItemKind::Path {
                    path: rect.clone(),
                    fallback_fill: Rgba::new(1.0, 0.0, 0.0, 1.0),
                },
            },
            rel_masks: vec![mask_path.clone()],
            target_scale: 1.0,
            max_dim: 768.0,
            extra_fonts: &[],
        });
        pool.submit(ClipBakeRequest {
            id,
            job_key: 20,
            seq: 0,
            content_fingerprint: 1,
            baked_scale: 2.0,
            is_preview: false,
            priority: true,
            item: RasterItem {
                transform: Transform2D::IDENTITY,
                kind: RasterItemKind::Path {
                    path: rect,
                    fallback_fill: Rgba::new(1.0, 0.0, 0.0, 1.0),
                },
            },
            rel_masks: vec![mask_path],
            target_scale: 2.0,
            max_dim: 2048.0,
            extra_fonts: &[],
        });
        assert!(pool.has_pending());

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut collected = Vec::new();
        while Instant::now() < deadline {
            collected.extend(pool.take_ready(4));
            if !pool.has_pending() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!pool.has_pending());
        let latest = collected.into_iter().last().expect("completed clip bake");
        assert_eq!(latest.job_key, 20);
        assert_eq!(latest.baked_scale, 2.0);
        match latest.output {
            ClipBakeOutput::Image {
                padded_width,
                padded_height,
                padded_bgra,
                hit_mask,
                ..
            } => {
                assert!(padded_width >= 80);
                assert!(padded_height >= 80);
                assert_eq!(
                    padded_bgra.len(),
                    (padded_width as usize) * (padded_height as usize) * 4
                );
                assert!(hit_mask.is_some());
            }
            ClipBakeOutput::Empty => panic!("expected non-empty baked clip output"),
        }
    }
}
