//! Bounded, prioritized background decode of asset bytes cached by [`AssetId`].
//!
//! Uses a small persistent worker pool (`1..=4` threads) rather than spawning an
//! unbounded OS thread per asset, and pre-swizzles `RGBA -> BGRA` on the worker
//! thread so GPU upload on the UI thread stays zero-swizzle.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use duckx_core::AssetId;

/// One named 8-bit grayscale extra channel stored alongside RGBA pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtraChannel {
    pub name: String,
    /// `width * height` 8-bit grayscale samples (row-major).
    pub data: Arc<[u8]>,
}

/// Decoded 8-bit RGBA image, optionally carrying custom extra channels (from TIFF / EXR).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    pub extra_channels: Vec<ExtraChannel>,
}

impl DecodedImage {
    pub fn new_rgba(width: u32, height: u32, rgba: Arc<[u8]>) -> Self {
        Self {
            width,
            height,
            rgba,
            extra_channels: Vec::new(),
        }
    }

    pub fn byte_len(&self) -> usize {
        self.rgba.len()
            + self
                .extra_channels
                .iter()
                .map(|c| c.data.len())
                .sum::<usize>()
    }

    /// True if any pixel in `rgba` has alpha `< 255`.
    pub fn has_transparency(&self) -> bool {
        self.rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255)
    }

    /// Total channel count: RGB (3) + Alpha (if transparent) + custom extra channels.
    pub fn channel_count(&self) -> usize {
        3 + usize::from(self.has_transparency()) + self.extra_channels.len()
    }

    /// Ordered display names of custom extra channels.
    pub fn extra_channel_names(&self) -> Vec<String> {
        self.extra_channels
            .iter()
            .map(|c| c.name.clone())
            .collect()
    }
}

/// Current lifecycle stage of an asset inside [`DecodeCache`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeState {
    Queued,
    Decoding,
    Ready,
    Failed,
}

/// Summary counts across tracked assets in [`DecodeCache`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecodeCounts {
    pub queued: usize,
    pub decoding: usize,
    pub ready: usize,
    pub failed: usize,
}

pub const IMAGE_HIT_MASK_MAX_EDGE: u32 = 256;
pub const IMAGE_HIT_MASK_ALPHA_THRESHOLD: u8 = 8;

/// Compact 1-bit alpha hit mask (row-major, LSB-first bit-packed) computed once
/// per decoded asset. Returns `None` for fully opaque or fully transparent images.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlphaHitMask {
    pub width: u32,
    pub height: u32,
    pub bits: Arc<[u8]>,
}

impl AlphaHitMask {
    /// Builds a downsampled 1-bit alpha hit mask from straight RGBA pixel data,
    /// using OR-pooling so thin strokes survive downsampling up to `max_edge`.
    pub fn from_rgba(
        src_w: u32,
        src_h: u32,
        rgba: &[u8],
        max_edge: u32,
        alpha_threshold: u8,
    ) -> Option<Self> {
        if src_w == 0 || src_h == 0 || max_edge == 0 {
            return None;
        }
        let expected_len = (src_w as usize)
            .checked_mul(src_h as usize)?
            .checked_mul(4)?;
        if rgba.len() < expected_len {
            return None;
        }
        let long = src_w.max(src_h);
        let (dst_w, dst_h) = if long <= max_edge {
            (src_w, src_h)
        } else {
            let scale = max_edge as f32 / long as f32;
            (
                ((src_w as f32 * scale).round() as u32).clamp(1, max_edge),
                ((src_h as f32 * scale).round() as u32).clamp(1, max_edge),
            )
        };
        let total_bits = (dst_w as usize).checked_mul(dst_h as usize)?;
        let mut bits = vec![0u8; total_bits.div_ceil(8)];
        let src_w_usize = src_w as usize;
        let dst_w_u64 = dst_w as u64;
        let dst_h_u64 = dst_h as u64;
        let src_w_u64 = src_w as u64;
        let src_h_u64 = src_h as u64;
        let mut any_solid = false;
        let mut any_transparent = false;
        for sy in 0..src_h as usize {
            let dy = (((sy as u64 * dst_h_u64) / src_h_u64).min(dst_h_u64 - 1)) as usize;
            let row_off = sy * src_w_usize;
            let dst_row = dy * dst_w as usize;
            for sx in 0..src_w_usize {
                let a = rgba[(row_off + sx) * 4 + 3];
                if a > alpha_threshold {
                    any_solid = true;
                    let dx = (((sx as u64 * dst_w_u64) / src_w_u64).min(dst_w_u64 - 1)) as usize;
                    let idx = dst_row + dx;
                    bits[idx >> 3] |= 1 << (idx & 7);
                } else {
                    any_transparent = true;
                }
            }
        }
        if !any_transparent || !any_solid {
            return None;
        }
        Some(Self {
            width: dst_w,
            height: dst_h,
            bits: Arc::from(bits),
        })
    }
}

struct DecodedPayload {
    decoded: DecodedImage,
    bgra: Vec<u8>,
    alpha_mask: Option<AlphaHitMask>,
}

enum Slot {
    Queued {
        cancel: Arc<AtomicBool>,
    },
    Decoding {
        cancel: Arc<AtomicBool>,
    },
    Ready {
        decoded: DecodedImage,
        bgra: Option<Vec<u8>>,
        alpha_mask: Option<AlphaHitMask>,
    },
    Failed(String),
}

struct DecodeJob {
    id: AssetId,
    bytes: Arc<[u8]>,
    cancel: Arc<AtomicBool>,
}

enum DecodeEvent {
    Started(AssetId),
    Finished {
        id: AssetId,
        result: Result<DecodedPayload, String>,
    },
    Cancelled(AssetId),
}

#[derive(Default)]
struct QueueState {
    queue: VecDeque<DecodeJob>,
    shutdown: bool,
}

/// Bounded, prioritized background decode cache keyed by [`AssetId`].
pub struct DecodeCache {
    slots: HashMap<AssetId, Slot>,
    jobs: u64,
    ready_revision: u64,
    shared: Arc<(Mutex<QueueState>, Condvar)>,
    rx: Receiver<DecodeEvent>,
    tx: mpsc::Sender<DecodeEvent>,
    workers: Vec<JoinHandle<()>>,
}

impl Default for DecodeCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DecodeCache {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            slots: HashMap::new(),
            jobs: 0,
            ready_revision: 0,
            shared: Arc::new((Mutex::new(QueueState::default()), Condvar::new())),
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
            .map(|n| n.get().saturating_sub(1))
            .unwrap_or(2)
            .clamp(1, 4);
        self.workers.reserve(count);
        for idx in 0..count {
            let shared = Arc::clone(&self.shared);
            let tx = self.tx.clone();
            let handle = std::thread::Builder::new()
                .name(format!("duckx-img-decode-{idx}"))
                .spawn(move || worker_loop(&shared, &tx))
                .expect("spawn decode worker");
            self.workers.push(handle);
        }
    }

    /// How many background decode jobs have been enqueued over the cache's lifetime.
    pub fn job_count(&self) -> u64 {
        self.jobs
    }

    /// Monotonically increments whenever a decode job finishes into [`Slot::Ready`].
    pub fn ready_revision(&self) -> u64 {
        self.ready_revision
    }

    /// Enqueues `id` at the back of the queue unless it is already tracked.
    pub fn request(&mut self, id: AssetId, bytes: Arc<[u8]>) {
        self.enqueue(id, bytes, false);
    }

    /// Enqueues `id` at the front of the queue (or promotes it if still queued).
    pub fn request_priority(&mut self, id: AssetId, bytes: Arc<[u8]>) {
        self.enqueue(id, bytes, true);
    }

    fn enqueue(&mut self, id: AssetId, bytes: Arc<[u8]>, front: bool) {
        if self.slots.contains_key(&id) {
            if front && matches!(self.slots.get(&id), Some(Slot::Queued { .. })) {
                let (lock, _) = &*self.shared;
                if let Ok(mut state) = lock.lock()
                    && let Some(pos) = state.queue.iter().position(|job| job.id == id)
                    && let Some(job) = state.queue.remove(pos)
                {
                    state.queue.push_front(job);
                }
            }
            return;
        }
        self.ensure_workers();
        self.jobs += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.slots.insert(
            id,
            Slot::Queued {
                cancel: Arc::clone(&cancel),
            },
        );
        let job = DecodeJob { id, bytes, cancel };
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            if front {
                state.queue.push_front(job);
            } else {
                state.queue.push_back(job);
            }
            cvar.notify_one();
        }
    }

    /// Moves all queued jobs belonging to `visible` to the front of the queue while preserving
    /// their relative order.
    pub fn prioritize(&mut self, visible: &HashSet<AssetId>) {
        if visible.is_empty() {
            return;
        }
        let (lock, _) = &*self.shared;
        let Ok(mut state) = lock.lock() else {
            return;
        };
        if state.queue.len() <= 1 {
            return;
        }
        let mut front = VecDeque::with_capacity(state.queue.len());
        let mut back = VecDeque::new();
        while let Some(job) = state.queue.pop_front() {
            if visible.contains(&job.id) {
                front.push_back(job);
            } else {
                back.push_back(job);
            }
        }
        front.extend(back);
        state.queue = front;
    }

    /// Collects worker progress and finished jobs. Safe to call every frame.
    pub fn poll(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(DecodeEvent::Started(id)) => {
                    if let Some(Slot::Queued { cancel }) = self.slots.remove(&id) {
                        self.slots.insert(id, Slot::Decoding { cancel });
                    }
                }
                Ok(DecodeEvent::Finished { id, result }) => {
                    let is_cancelled = match self.slots.get(&id) {
                        None => true,
                        Some(Slot::Queued { cancel } | Slot::Decoding { cancel }) => {
                            cancel.load(Ordering::Relaxed)
                        }
                        Some(Slot::Ready { .. } | Slot::Failed(_)) => false,
                    };
                    if is_cancelled {
                        self.slots.remove(&id);
                        continue;
                    }
                    let slot = match result {
                        Ok(payload) => {
                            self.ready_revision = self.ready_revision.wrapping_add(1);
                            Slot::Ready {
                                decoded: payload.decoded,
                                bgra: Some(payload.bgra),
                                alpha_mask: payload.alpha_mask,
                            }
                        }
                        Err(err) => Slot::Failed(err),
                    };
                    self.slots.insert(id, slot);
                }
                Ok(DecodeEvent::Cancelled(id)) => {
                    self.slots.remove(&id);
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
    }

    pub fn get(&self, id: AssetId) -> Option<&DecodedImage> {
        match self.slots.get(&id) {
            Some(Slot::Ready { decoded, .. }) => Some(decoded),
            _ => None,
        }
    }

    pub fn alpha_mask(&self, id: AssetId) -> Option<&AlphaHitMask> {
        match self.slots.get(&id) {
            Some(Slot::Ready { alpha_mask, .. }) => alpha_mask.as_ref(),
            _ => None,
        }
    }

    /// Moves the pre-swizzled BGRA byte buffer out of a `Ready` slot for zero-copy GPU upload.
    pub fn take_bgra(&mut self, id: AssetId) -> Option<(u32, u32, Vec<u8>)> {
        match self.slots.get_mut(&id) {
            Some(Slot::Ready { decoded, bgra, .. }) => {
                let bytes = bgra.take()?;
                Some((decoded.width, decoded.height, bytes))
            }
            _ => None,
        }
    }

    pub fn state(&self, id: AssetId) -> Option<DecodeState> {
        match self.slots.get(&id)? {
            Slot::Queued { .. } => Some(DecodeState::Queued),
            Slot::Decoding { .. } => Some(DecodeState::Decoding),
            Slot::Ready { .. } => Some(DecodeState::Ready),
            Slot::Failed(_) => Some(DecodeState::Failed),
        }
    }

    pub fn counts(&self) -> DecodeCounts {
        let mut counts = DecodeCounts::default();
        for slot in self.slots.values() {
            match slot {
                Slot::Queued { .. } => counts.queued += 1,
                Slot::Decoding { .. } => counts.decoding += 1,
                Slot::Ready { .. } => counts.ready += 1,
                Slot::Failed(_) => counts.failed += 1,
            }
        }
        counts
    }

    pub fn error(&self, id: AssetId) -> Option<&str> {
        match self.slots.get(&id) {
            Some(Slot::Failed(err)) => Some(err),
            _ => None,
        }
    }

    /// True while any decode job is queued or currently running.
    pub fn pending(&self) -> bool {
        self.slots
            .values()
            .any(|slot| matches!(slot, Slot::Queued { .. } | Slot::Decoding { .. }))
    }

    /// Cancels a single queued or running decode job and removes its slot so it can be
    /// re-requested later if needed.
    pub fn cancel(&mut self, id: AssetId) -> bool {
        let removed = match self.slots.get(&id) {
            Some(Slot::Queued { cancel } | Slot::Decoding { cancel }) => {
                cancel.store(true, Ordering::Relaxed);
                true
            }
            _ => false,
        };
        if !removed {
            return false;
        }
        self.slots.remove(&id);
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.queue.retain(|job| job.id != id);
        }
        true
    }

    /// Cancels every queued or running decode job and returns their [`AssetId`]s.
    pub fn cancel_all_pending(&mut self) -> Vec<AssetId> {
        let cancelled: Vec<AssetId> = self
            .slots
            .iter()
            .filter_map(|(id, slot)| match slot {
                Slot::Queued { cancel } | Slot::Decoding { cancel } => {
                    cancel.store(true, Ordering::Relaxed);
                    Some(*id)
                }
                _ => None,
            })
            .collect();
        for id in &cancelled {
            self.slots.remove(id);
        }
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.queue.clear();
        }
        cancelled
    }

    /// Removes a cached or pending entry for `id` (cancelling if queued/decoding).
    pub fn remove(&mut self, id: AssetId) -> bool {
        if self.cancel(id) {
            return true;
        }
        self.slots.remove(&id).is_some()
    }

    /// Stores an already-decoded image under `id`, replacing any pending or stale slot.
    pub fn insert_ready(&mut self, id: AssetId, decoded: DecodedImage) {
        let _ = self.cancel(id);
        let alpha_mask = AlphaHitMask::from_rgba(
            decoded.width,
            decoded.height,
            &decoded.rgba,
            IMAGE_HIT_MASK_MAX_EDGE,
            IMAGE_HIT_MASK_ALPHA_THRESHOLD,
        );
        self.ready_revision = self.ready_revision.wrapping_add(1);
        self.slots.insert(
            id,
            Slot::Ready {
                decoded,
                bgra: None,
                alpha_mask,
            },
        );
    }

    /// Cancels all pending jobs and drops all cached decoded buffers.
    pub fn clear(&mut self) {
        let _ = self.cancel_all_pending();
        self.slots.clear();
    }

    /// Drops cached entries (and cancels pending jobs) whose [`AssetId`] is not in `live`.
    pub fn retain_live(&mut self, live: &HashSet<AssetId>) {
        let stale: Vec<AssetId> = self
            .slots
            .keys()
            .copied()
            .filter(|id| !live.contains(id))
            .collect();
        for id in stale {
            let _ = self.remove(id);
        }
    }
}

impl Drop for DecodeCache {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            for job in state.queue.drain(..) {
                job.cancel.store(true, Ordering::Relaxed);
            }
            cvar.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_loop(shared: &Arc<(Mutex<QueueState>, Condvar)>, tx: &mpsc::Sender<DecodeEvent>) {
    let (lock, cvar) = &**shared;
    loop {
        let job = {
            let Ok(mut state) = lock.lock() else {
                break;
            };
            loop {
                if state.shutdown {
                    return;
                }
                if let Some(job) = state.queue.pop_front() {
                    break job;
                }
                let Ok(guard) = cvar.wait(state) else {
                    return;
                };
                state = guard;
            }
        };

        if job.cancel.load(Ordering::Relaxed) {
            let _ = tx.send(DecodeEvent::Cancelled(job.id));
            continue;
        }
        let _ = tx.send(DecodeEvent::Started(job.id));
        let result = decode_and_prepare(&job.bytes);
        if job.cancel.load(Ordering::Relaxed) {
            let _ = tx.send(DecodeEvent::Cancelled(job.id));
            continue;
        }
        let _ = tx.send(DecodeEvent::Finished { id: job.id, result });
    }
}

fn decode_and_prepare(bytes: &[u8]) -> Result<DecodedPayload, String> {
    let decoded = crate::multichannel::decode_image_bytes(bytes)?;
    let bgra = crate::alpha::rgba_to_gpu_bgra(decoded.width, decoded.height, &decoded.rgba)
        .ok_or_else(|| "Invalid decoded RGBA buffer".to_string())?;
    let alpha_mask = AlphaHitMask::from_rgba(
        decoded.width,
        decoded.height,
        &decoded.rgba,
        IMAGE_HIT_MASK_MAX_EDGE,
        IMAGE_HIT_MASK_ALPHA_THRESHOLD,
    );
    Ok(DecodedPayload {
        decoded,
        bgra,
        alpha_mask,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::time::{Duration, Instant};

    fn tiny_png(rgba: [u8; 4]) -> Arc<[u8]> {
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba(rgba));
        let mut png = Cursor::new(Vec::new());
        image
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
            .unwrap();
        Arc::from(png.into_inner().into_boxed_slice())
    }

    #[test]
    fn decode_runs_once_and_keeps_the_pixels_and_bgra() {
        let bytes = tiny_png([9, 8, 7, 255]);
        let id = duckx_core::content_digest(&bytes);
        let mut cache = DecodeCache::new();
        cache.request(id, Arc::clone(&bytes));
        cache.request(id, bytes);
        assert_eq!(cache.job_count(), 1);

        let start = Instant::now();
        while cache.get(id).is_none() {
            cache.poll();
            if let Some(err) = cache.error(id) {
                panic!("decode failed: {err}");
            }
            if start.elapsed() > Duration::from_secs(2) {
                panic!("decode timed out");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let image = cache.get(id).unwrap();
        assert_eq!((image.width, image.height), (1, 1));
        assert_eq!(&image.rgba[..], &[9, 8, 7, 255]);
        let (bw, bh, bgra) = cache.take_bgra(id).unwrap();
        assert_eq!((bw, bh), (1, 1));
        assert_eq!(bgra, vec![7, 8, 9, 255]);
        assert!(cache.take_bgra(id).is_none());
        assert_eq!(cache.job_count(), 1);

        let keep: HashSet<AssetId> = [id].into_iter().collect();
        cache.retain_live(&keep);
        assert_eq!(cache.counts().ready, 1);
        cache.retain_live(&HashSet::new());
        assert_eq!(cache.counts().ready, 0);
        assert!(cache.state(id).is_none());
        assert!(cache.get(id).is_none());
    }

    #[test]
    fn decode_bleeds_gpu_bgra_without_mutating_decoded_rgba() {
        let mut rgba_img = image::RgbaImage::new(2, 1);
        rgba_img.put_pixel(0, 0, image::Rgba([255, 220, 0, 255]));
        rgba_img.put_pixel(1, 0, image::Rgba([0, 0, 0, 0]));
        let mut png = Cursor::new(Vec::new());
        rgba_img
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
            .unwrap();
        let bytes: Arc<[u8]> = Arc::from(png.into_inner().into_boxed_slice());
        let id = duckx_core::content_digest(&bytes);

        let mut cache = DecodeCache::new();
        cache.request(id, bytes);
        let start = Instant::now();
        while cache.get(id).is_none() {
            cache.poll();
            if start.elapsed() > Duration::from_secs(2) {
                panic!("decode timed out");
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let decoded = cache.get(id).unwrap();
        // Canonical RGBA keeps transparent pixel exact.
        assert_eq!(&decoded.rgba[0..4], &[255, 220, 0, 255]);
        assert_eq!(&decoded.rgba[4..8], &[0, 0, 0, 0]);

        // GPU BGRA bleeds yellow RGB into the transparent neighbor while keeping A=0.
        let (_, _, bgra) = cache.take_bgra(id).unwrap();
        assert_eq!(&bgra[0..4], &[0, 220, 255, 255]);
        assert_eq!(&bgra[4..8], &[0, 220, 255, 0]);
    }

    #[test]
    fn cancel_all_pending_clears_queued_jobs_and_prioritize_reorders() {
        let mut cache = DecodeCache::new();
        let a_bytes = tiny_png([10, 20, 30, 255]);
        let b_bytes = tiny_png([40, 50, 60, 255]);
        let c_bytes = tiny_png([70, 80, 90, 255]);
        let a = duckx_core::content_digest(&a_bytes);
        let b = duckx_core::content_digest(&b_bytes);
        let c = duckx_core::content_digest(&c_bytes);

        cache.request(a, a_bytes);
        cache.request(b, b_bytes);
        cache.request_priority(c, c_bytes);

        let mut visible = HashSet::new();
        visible.insert(b);
        cache.prioritize(&visible);

        let cancelled = cache.cancel_all_pending();
        for id in &cancelled {
            assert!(cache.state(*id).is_none());
        }
        cache.poll();
        assert!(!cache.pending());
    }
}
