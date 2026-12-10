//! Async background worker pool and resolution policy for Comic Grid panel bakes.
//!
//! Moves CPU polygon masking, bilinear resampling, RGBA->BGRA swizzling, and
//! 1px edge-clamp padding off the UI thread with per-panel latest-wins coalescing.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use duckx_core::{ObjectId, Transform2D};
use duckx_render::{pad_bgra_edge_clamp, rasterize_comic_panel_image, rgba_to_gpu_bgra};

pub(crate) type ComicPanelKey = (ObjectId, u32);

pub(crate) const COMIC_PREVIEW_MAX_DIM: f32 = 384.0;

/// Power-of-two target bake resolution bucket (`256..=4096`) for a panel's physical on-screen edge.
pub(crate) fn comic_target_max_dim(physical_edge: f32) -> f32 {
    if !physical_edge.is_finite() || physical_edge <= 256.0 {
        return 256.0;
    }
    2.0_f32
        .powf(physical_edge.min(4096.0).log2().ceil())
        .clamp(256.0, 4096.0)
}

/// Axis-aligned bounding box `(xmin, ymin, xmax, ymax)` of a polygon slice.
pub(crate) fn poly_slice_aabb(poly: &[(f32, f32)]) -> (f32, f32, f32, f32) {
    if poly.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let mut xmin = f32::INFINITY;
    let mut ymin = f32::INFINITY;
    let mut xmax = f32::NEG_INFINITY;
    let mut ymax = f32::NEG_INFINITY;
    for &(x, y) in poly {
        xmin = xmin.min(x);
        ymin = ymin.min(y);
        xmax = xmax.max(x);
        ymax = ymax.max(y);
    }
    (xmin, ymin, xmax, ymax)
}

/// Returns `true` when a panel polygon and grid transform form an unrotated, positively-scaled
/// axis-aligned rectangle that can be cover-fitted, panned, zoomed, and clipped directly on the GPU
/// without CPU rebaking.
pub(crate) fn comic_panel_can_use_direct_gpu(poly: &[(f32, f32)], transform: Transform2D) -> bool {
    if !transform.rotation.is_finite()
        || transform.rotation.abs() > 1e-4
        || !transform.scale.x.is_finite()
        || !transform.scale.y.is_finite()
        || transform.scale.x <= 1e-4
        || transform.scale.y <= 1e-4
    {
        return false;
    }
    if poly.len() != 4 {
        return false;
    }
    let (xmin, ymin, xmax, ymax) = poly_slice_aabb(poly);
    let w = xmax - xmin;
    let h = ymax - ymin;
    if !w.is_finite() || !h.is_finite() || w <= 0.5 || h <= 0.5 {
        return false;
    }
    let tol = 1e-2;
    for &(x, y) in poly {
        let on_x = (x - xmin).abs() <= tol || (x - xmax).abs() <= tol;
        let on_y = (y - ymin).abs() <= tol || (y - ymax).abs() <= tol;
        if !on_x || !on_y {
            return false;
        }
    }
    let mut double_area = 0.0_f32;
    for i in 0..4 {
        let (x0, y0) = poly[i];
        let (x1, y1) = poly[(i + 1) % 4];
        double_area += x0 * y1 - x1 * y0;
    }
    let area = double_area.abs() * 0.5;
    (area - w * h).abs() <= (w.max(h) * 0.05).max(1.0)
}

/// Rotated grid-local AABB `(rxmin, rymin, rxmax, rymax)` for `poly` rotated clockwise by
/// `rotation_radians` around `pivot`. Matches `duckx_render::masked_image::rotate_corners_aabb`.
pub(crate) fn comic_panel_rotated_aabb(
    poly: &[(f32, f32)],
    pivot: (f32, f32),
    rotation_radians: f32,
) -> (f32, f32, f32, f32) {
    let (xmin, ymin, xmax, ymax) = poly_slice_aabb(poly);
    if !(rotation_radians.is_finite() && rotation_radians.abs() > 1e-4) {
        return (xmin, ymin, xmax, ymax);
    }
    let (sin_r, cos_r) = rotation_radians.sin_cos();
    let mut rmin_x = f32::INFINITY;
    let mut rmin_y = f32::INFINITY;
    let mut rmax_x = f32::NEG_INFINITY;
    let mut rmax_y = f32::NEG_INFINITY;
    for &(px, py) in &[(xmin, ymin), (xmax, ymin), (xmax, ymax), (xmin, ymax)] {
        let dx = px - pivot.0;
        let dy = py - pivot.1;
        let rx = pivot.0 + dx * cos_r - dy * sin_r;
        let ry = pivot.1 + dx * sin_r + dy * cos_r;
        rmin_x = rmin_x.min(rx);
        rmin_y = rmin_y.min(ry);
        rmax_x = rmax_x.max(rx);
        rmax_y = rmax_y.max(ry);
    }
    (rmin_x, rmin_y, rmax_x, rmax_y)
}

/// Input job submitted to [`ComicBakePool`].
pub(crate) struct ComicBakeRequest {
    pub key: ComicPanelKey,
    pub job_key: u64,
    pub seq: u64,
    pub content_fingerprint: u64,
    pub geometry_fingerprint: u64,
    pub baked_max_dim: f32,
    pub is_preview: bool,
    pub priority: bool,
    pub source_rgba: Arc<[u8]>,
    pub src_w: u32,
    pub src_h: u32,
    pub poly: Vec<(f32, f32)>,
    pub grid_center: (f32, f32),
    pub rotation_radians: f32,
    pub content_offset: (f32, f32),
    pub content_scale: f32,
    pub max_dim: f32,
    pub radius: f32,
}

/// Completed pre-swizzled, edge-padded Comic panel bake ready for GPU upload on the UI thread.
pub(crate) struct CompletedComicBake {
    pub key: ComicPanelKey,
    pub job_key: u64,
    pub seq: u64,
    pub content_fingerprint: u64,
    pub geometry_fingerprint: u64,
    pub baked_max_dim: f32,
    pub is_preview: bool,
    pub padded_width: u32,
    pub padded_height: u32,
    pub padded_bgra: Vec<u8>,
    pub aabb: (f32, f32, f32, f32),
}

enum ComicBakeEvent {
    Completed(CompletedComicBake),
    Failed { key: ComicPanelKey, job_key: u64 },
    Skipped { key: ComicPanelKey, job_key: u64 },
}

#[derive(Default)]
struct ComicBakeQueueState {
    queue: VecDeque<ComicBakeRequest>,
    latest_keys: HashMap<ComicPanelKey, u64>,
    shutdown: bool,
}

/// Bounded background worker pool that rasterizes, swizzles, and edge-pads Comic Grid panels
/// off the UI thread with per-panel latest-wins coalescing.
pub(crate) struct ComicBakePool {
    pending: HashMap<ComicPanelKey, u64>,
    ready: HashMap<ComicPanelKey, CompletedComicBake>,
    next_seq: u64,
    shared: Arc<(Mutex<ComicBakeQueueState>, Condvar)>,
    rx: Receiver<ComicBakeEvent>,
    tx: Sender<ComicBakeEvent>,
    workers: Vec<JoinHandle<()>>,
}

impl Default for ComicBakePool {
    fn default() -> Self {
        Self::new()
    }
}

impl ComicBakePool {
    pub(crate) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            pending: HashMap::new(),
            ready: HashMap::new(),
            next_seq: 0,
            shared: Arc::new((Mutex::new(ComicBakeQueueState::default()), Condvar::new())),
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
                .name(format!("duckx-comic-bake-{idx}"))
                .spawn(move || comic_bake_worker_loop(&shared, &tx))
                .expect("spawn comic bake worker");
            self.workers.push(handle);
        }
    }

    /// Enqueues `req`, coalescing any stale queued job for the same `req.key`.
    pub(crate) fn submit(&mut self, mut req: ComicBakeRequest) {
        if self.pending.get(&req.key) == Some(&req.job_key) {
            return;
        }
        if self
            .ready
            .get(&req.key)
            .is_some_and(|done| done.job_key == req.job_key)
        {
            return;
        }
        self.ensure_workers();
        self.next_seq = self.next_seq.wrapping_add(1);
        req.seq = self.next_seq;
        let key = req.key;
        let job_key = req.job_key;
        let priority = req.priority;
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.queue.retain(|existing| existing.key != key);
            state.latest_keys.insert(key, job_key);
            if priority {
                state.queue.push_front(req);
            } else {
                state.queue.push_back(req);
            }
            cvar.notify_one();
        }
        self.pending.insert(key, job_key);
    }

    /// Drains all completed/failed/skipped worker events without blocking.
    pub(crate) fn drain_events(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                ComicBakeEvent::Completed(done) => {
                    if self.pending.get(&done.key) == Some(&done.job_key) {
                        self.pending.remove(&done.key);
                    }
                    let is_newer_than_ready = self
                        .ready
                        .get(&done.key)
                        .is_none_or(|existing| done.seq > existing.seq);
                    if is_newer_than_ready {
                        self.ready.insert(done.key, done);
                    }
                }
                ComicBakeEvent::Failed { key, job_key }
                | ComicBakeEvent::Skipped { key, job_key } => {
                    if self.pending.get(&key) == Some(&job_key) {
                        self.pending.remove(&key);
                    }
                }
            }
        }
    }

    /// Drains worker events and returns up to `max_count` ready bakes for GPU upload.
    pub(crate) fn take_ready(&mut self, max_count: usize) -> Vec<CompletedComicBake> {
        self.drain_events();
        if max_count == 0 || self.ready.is_empty() {
            return Vec::new();
        }
        let keys: Vec<ComicPanelKey> = self.ready.keys().copied().take(max_count).collect();
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(done) = self.ready.remove(&key) {
                out.push(done);
            }
        }
        out
    }

    /// Drops queued, pending, and ready jobs for panels no longer in `live`.
    pub(crate) fn retain_live(&mut self, live: &HashSet<ComicPanelKey>) {
        self.pending.retain(|key, _| live.contains(key));
        self.ready.retain(|key, _| live.contains(key));
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.queue.retain(|req| live.contains(&req.key));
            state.latest_keys.retain(|key, _| live.contains(key));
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

impl Drop for ComicBakePool {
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

fn comic_bake_worker_loop(
    shared: &Arc<(Mutex<ComicBakeQueueState>, Condvar)>,
    tx: &Sender<ComicBakeEvent>,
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
                    if state.latest_keys.get(&req.key) != Some(&req.job_key) {
                        let _ = tx.send(ComicBakeEvent::Skipped {
                            key: req.key,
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

        let event = execute_comic_bake_request(req);
        let _ = tx.send(event);
    }
}

fn execute_comic_bake_request(req: ComicBakeRequest) -> ComicBakeEvent {
    let key = req.key;
    let job_key = req.job_key;
    let Some(baked) = rasterize_comic_panel_image(
        &req.source_rgba,
        req.src_w,
        req.src_h,
        &req.poly,
        req.grid_center,
        req.rotation_radians,
        req.content_offset,
        req.content_scale,
        req.max_dim,
        req.radius,
    ) else {
        return ComicBakeEvent::Failed { key, job_key };
    };
    let Some(bgra) = rgba_to_gpu_bgra(baked.width, baked.height, &baked.rgba) else {
        return ComicBakeEvent::Failed { key, job_key };
    };
    let Some((padded_width, padded_height, padded_bgra)) =
        pad_bgra_edge_clamp(baked.width, baked.height, &bgra)
    else {
        return ComicBakeEvent::Failed { key, job_key };
    };
    ComicBakeEvent::Completed(CompletedComicBake {
        key,
        job_key,
        seq: req.seq,
        content_fingerprint: req.content_fingerprint,
        geometry_fingerprint: req.geometry_fingerprint,
        baked_max_dim: req.baked_max_dim,
        is_preview: req.is_preview,
        padded_width,
        padded_height,
        padded_bgra,
        aabb: baked.aabb,
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use duckx_core::{ComicGrid, NewObject, Session, Transform2D, Vec2, rect_poly};

    use super::*;

    #[test]
    fn comic_target_max_dim_buckets_to_powers_of_two() {
        assert_eq!(comic_target_max_dim(f32::NAN), 256.0);
        assert_eq!(comic_target_max_dim(0.0), 256.0);
        assert_eq!(comic_target_max_dim(120.0), 256.0);
        assert_eq!(comic_target_max_dim(256.0), 256.0);
        assert_eq!(comic_target_max_dim(257.0), 512.0);
        assert_eq!(comic_target_max_dim(512.0), 512.0);
        assert_eq!(comic_target_max_dim(700.0), 1024.0);
        assert_eq!(comic_target_max_dim(1440.0), 2048.0);
        assert_eq!(comic_target_max_dim(3000.0), 4096.0);
        assert_eq!(comic_target_max_dim(9000.0), 4096.0);
    }

    #[test]
    fn comic_bake_pool_executes_and_coalesces_stale_jobs() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let duckx_core::OpResult::Done(id) = session.exec(duckx_core::AddObject {
            name: "comic".into(),
            object: NewObject::ComicGrid(ComicGrid::with_size(200.0, 200.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add comic grid");
        };

        let key = (id, 0);
        let src: Arc<[u8]> = Arc::from(vec![255u8; 256 * 256 * 4]);
        let poly = rect_poly(0.0, 0.0, 200.0, 200.0);

        let mut pool = ComicBakePool::new();
        pool.submit(ComicBakeRequest {
            key,
            job_key: 10,
            seq: 0,
            content_fingerprint: 1,
            geometry_fingerprint: 1,
            baked_max_dim: 256.0,
            is_preview: true,
            priority: false,
            source_rgba: Arc::clone(&src),
            src_w: 256,
            src_h: 256,
            poly: poly.clone(),
            grid_center: (100.0, 100.0),
            rotation_radians: 0.0,
            content_offset: (0.0, 0.0),
            content_scale: 1.0,
            max_dim: 256.0,
            radius: 0.0,
        });
        pool.submit(ComicBakeRequest {
            key,
            job_key: 20,
            seq: 0,
            content_fingerprint: 1,
            geometry_fingerprint: 1,
            baked_max_dim: 512.0,
            is_preview: false,
            priority: true,
            source_rgba: src,
            src_w: 256,
            src_h: 256,
            poly,
            grid_center: (100.0, 100.0),
            rotation_radians: 0.0,
            content_offset: (0.0, 0.0),
            content_scale: 1.0,
            max_dim: 512.0,
            radius: 0.0,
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
        let latest = collected.into_iter().last().expect("completed comic bake");
        assert_eq!(latest.key, key);
        assert_eq!(latest.job_key, 20);
        assert_eq!(latest.baked_max_dim, 512.0);
        assert!(!latest.is_preview);
        assert!(latest.padded_width >= 258);
        assert!(latest.padded_height >= 258);
        assert_eq!(
            latest.padded_bgra.len(),
            (latest.padded_width as usize) * (latest.padded_height as usize) * 4
        );
    }

    #[test]
    fn comic_panel_can_use_direct_gpu_accepts_axis_aligned_rects_and_rejects_slanted_or_rotated() {
        let rect = rect_poly(10.0, 20.0, 210.0, 140.0);
        assert!(comic_panel_can_use_direct_gpu(&rect, Transform2D::IDENTITY));
        assert!(comic_panel_can_use_direct_gpu(
            &rect,
            Transform2D {
                translation: Vec2::new(50.0, -20.0),
                rotation: 0.0,
                scale: Vec2::new(1.5, 2.0),
            }
        ));
        // Rotated grid must fall back to CPU bake.
        assert!(!comic_panel_can_use_direct_gpu(
            &rect,
            Transform2D {
                translation: Vec2::ZERO,
                rotation: 0.15,
                scale: Vec2::new(1.0, 1.0),
            }
        ));
        // Flipped scale must fall back to CPU bake.
        assert!(!comic_panel_can_use_direct_gpu(
            &rect,
            Transform2D {
                translation: Vec2::ZERO,
                rotation: 0.0,
                scale: Vec2::new(-1.0, 1.0),
            }
        ));
        // Slanted quadrilateral must fall back to CPU bake.
        let slanted = vec![(0.0, 0.0), (100.0, 10.0), (100.0, 100.0), (0.0, 100.0)];
        assert!(!comic_panel_can_use_direct_gpu(
            &slanted,
            Transform2D::IDENTITY
        ));
        // Triangle/pentagon must fall back to CPU bake.
        let tri = vec![(0.0, 0.0), (100.0, 0.0), (50.0, 100.0)];
        assert!(!comic_panel_can_use_direct_gpu(&tri, Transform2D::IDENTITY));
    }

    #[test]
    fn comic_bake_pool_delivers_completed_frame_while_newer_job_is_pending() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let duckx_core::OpResult::Done(id) = session.exec(duckx_core::AddObject {
            name: "comic".into(),
            object: NewObject::ComicGrid(ComicGrid::with_size(200.0, 200.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add comic grid");
        };

        let key = (id, 0);
        let src: Arc<[u8]> = Arc::from(vec![255u8; 64 * 64 * 4]);
        let poly = rect_poly(0.0, 0.0, 100.0, 100.0);

        let mut pool = ComicBakePool::new();
        pool.submit(ComicBakeRequest {
            key,
            job_key: 1,
            seq: 0,
            content_fingerprint: 1,
            geometry_fingerprint: 1,
            baked_max_dim: 256.0,
            is_preview: true,
            priority: true,
            source_rgba: Arc::clone(&src),
            src_w: 64,
            src_h: 64,
            poly: poly.clone(),
            grid_center: (50.0, 50.0),
            rotation_radians: 0.0,
            content_offset: (0.0, 0.0),
            content_scale: 1.0,
            max_dim: 256.0,
            radius: 0.0,
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        let first = loop {
            if let Some(done) = pool.take_ready(1).into_iter().next() {
                break done;
            }
            assert!(Instant::now() < deadline, "timed out waiting for job 1");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(first.job_key, 1);

        // Now simulate a completed event arriving while a newer pending job is in flight:
        // drain_events must keep the newer-than-ready completion rather than discarding it.
        pool.submit(ComicBakeRequest {
            key,
            job_key: 2,
            seq: 0,
            content_fingerprint: 2,
            geometry_fingerprint: 1,
            baked_max_dim: 256.0,
            is_preview: true,
            priority: true,
            source_rgba: Arc::clone(&src),
            src_w: 64,
            src_h: 64,
            poly: poly.clone(),
            grid_center: (50.0, 50.0),
            rotation_radians: 0.0,
            content_offset: (10.0, 0.0),
            content_scale: 1.0,
            max_dim: 256.0,
            radius: 0.0,
        });
        let done_2 = loop {
            if let Some(done) = pool.take_ready(1).into_iter().next() {
                break done;
            }
            assert!(Instant::now() < deadline, "timed out waiting for job 2");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(done_2.job_key, 2);

        // Submit job 3 and directly verify drain_events retains job 2 if job 2 arrives while job 3 is pending.
        pool.pending.insert(key, 999);
        pool.tx
            .send(ComicBakeEvent::Completed(CompletedComicBake {
                key,
                job_key: 2,
                seq: 2,
                content_fingerprint: 2,
                geometry_fingerprint: 1,
                baked_max_dim: 256.0,
                is_preview: true,
                padded_width: 4,
                padded_height: 4,
                padded_bgra: vec![0; 64],
                aabb: (0.0, 0.0, 100.0, 100.0),
            }))
            .unwrap();
        let ready = pool.take_ready(4);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].job_key, 2);
    }
}
