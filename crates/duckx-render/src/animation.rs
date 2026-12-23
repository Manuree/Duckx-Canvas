//! Multi-frame animation decoding, memory-budgeted background worker pool, and
//! still-frame extraction for GIF, Animated WebP, and APNG assets.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use duckx_core::AssetId;
use image::AnimationDecoder;
use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;

use crate::decode::{DecodeState, DecodedImage};
use crate::rasterize::RasterFormat;

/// Maximum number of frames decoded per animation to prevent runaway RAM/VRAM usage.
pub const MAX_ANIMATION_FRAMES: usize = 300;
/// Soft decoded RGBA memory budget per animation (128 MiB). Animations exceeding this
/// budget are uniformly downsampled during decode while preserving aspect ratio.
pub const MAX_ANIMATION_DECODED_BYTES: usize = 128 * 1024 * 1024;
/// Minimum display duration per frame in milliseconds (caps 60Hz).
pub const MIN_FRAME_DELAY_MS: u32 = 16;
/// Standard browser fallback delay for GIF/WebP frames encoded with 0ms or <= 10ms delay.
pub const DEFAULT_FALLBACK_DELAY_MS: u32 = 100;

/// One pre-swizzled, edge-clamped BGRA frame ready for zero-swizzle GPU upload.
#[derive(Clone, Debug)]
pub struct PreparedAnimationFrame {
    pub padded_width: u32,
    pub padded_height: u32,
    pub padded_bgra: Vec<u8>,
    pub delay_ms: u32,
}

/// Complete decoded animation prepared for GPU upload on the UI thread.
#[derive(Clone, Debug)]
pub struct PreparedAnimation {
    pub width: u32,
    pub height: u32,
    pub source_width: u32,
    pub source_height: u32,
    pub edge_pad: u32,
    pub frames: Vec<PreparedAnimationFrame>,
    pub total_duration_ms: u64,
    pub downsampled: bool,
}

/// Decoded RGBA animation frames (UI-framework-free).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedAnimationFrame {
    pub rgba: Arc<[u8]>,
    pub delay_ms: u32,
}

/// Multi-frame decoded RGBA animation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedAnimation {
    pub width: u32,
    pub height: u32,
    pub source_width: u32,
    pub source_height: u32,
    pub frames: Vec<DecodedAnimationFrame>,
    pub total_duration_ms: u64,
    pub downsampled: bool,
}

/// Normalizes a raw `image::Delay` into sane playback milliseconds following browser
/// conventions (`<= 10ms` becomes `100ms`, otherwise clamped to `>= 16ms`).
pub fn normalize_frame_delay_ms(delay: image::Delay) -> u32 {
    let (numer, denom) = delay.numer_denom_ms();
    let raw_ms = if denom == 0 {
        DEFAULT_FALLBACK_DELAY_MS
    } else {
        (u64::from(numer) / u64::from(denom)).min(u64::from(u32::MAX)) as u32
    };
    if raw_ms <= 10 {
        DEFAULT_FALLBACK_DELAY_MS
    } else {
        raw_ms.max(MIN_FRAME_DELAY_MS)
    }
}

/// Lightweight frame-count inspection for GIF, APNG, and Animated WebP.
/// Returns `Some(n)` when the bytes contain a multi-frame animation (`n > 1`).
pub fn inspect_animation_frame_count(bytes: &[u8]) -> Option<u32> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut pos = 8usize;
        while pos + 12 <= bytes.len() {
            let chunk_len =
                u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                    as usize;
            let chunk_type = &bytes[pos + 4..pos + 8];
            let data_start = pos + 8;
            let next_pos = data_start.checked_add(chunk_len)?.checked_add(4)?;
            if next_pos > bytes.len() {
                return None;
            }
            if chunk_type == b"acTL" && chunk_len >= 8 {
                let num_frames = u32::from_be_bytes([
                    bytes[data_start],
                    bytes[data_start + 1],
                    bytes[data_start + 2],
                    bytes[data_start + 3],
                ]);
                return (num_frames > 1).then_some(num_frames);
            }
            if chunk_type == b"IDAT" || chunk_type == b"IEND" {
                return None;
            }
            pos = next_pos;
        }
        return None;
    }

    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let mut pos = 12usize;
        let mut anmf_count = 0u32;
        while pos + 8 <= bytes.len() {
            let fourcc = &bytes[pos..pos + 4];
            let chunk_len = u32::from_le_bytes([
                bytes[pos + 4],
                bytes[pos + 5],
                bytes[pos + 6],
                bytes[pos + 7],
            ]) as usize;
            let data_start = pos + 8;
            let padded_len = chunk_len.saturating_add(chunk_len & 1);
            let next_pos = data_start.checked_add(padded_len)?;
            if data_start + chunk_len > bytes.len() {
                break;
            }
            if fourcc == b"ANMF" {
                anmf_count = anmf_count.saturating_add(1);
            }
            pos = next_pos;
        }
        return (anmf_count > 1).then_some(anmf_count);
    }

    if bytes.len() >= 14 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let packed = bytes[10];
        let mut pos = 13usize;
        if (packed & 0x80) != 0 {
            let gct_size = 3usize << ((packed & 0x07) as usize + 1);
            pos = pos.checked_add(gct_size)?;
            if pos > bytes.len() {
                return None;
            }
        }
        let mut count = 0u32;
        while pos < bytes.len() {
            match bytes[pos] {
                0x2C => {
                    count = count.saturating_add(1);
                    if pos + 10 > bytes.len() {
                        break;
                    }
                    let local_packed = bytes[pos + 9];
                    pos += 10;
                    if (local_packed & 0x80) != 0 {
                        let lct_size = 3usize << ((local_packed & 0x07) as usize + 1);
                        pos = pos.checked_add(lct_size)?;
                        if pos > bytes.len() {
                            break;
                        }
                    }
                    if pos >= bytes.len() {
                        break;
                    }
                    pos += 1;
                    while pos < bytes.len() {
                        let block_len = bytes[pos] as usize;
                        pos += 1;
                        if block_len == 0 {
                            break;
                        }
                        pos = pos.checked_add(block_len)?;
                        if pos > bytes.len() {
                            break;
                        }
                    }
                }
                0x21 => {
                    if pos + 2 > bytes.len() {
                        break;
                    }
                    pos += 2;
                    while pos < bytes.len() {
                        let block_len = bytes[pos] as usize;
                        pos += 1;
                        if block_len == 0 {
                            break;
                        }
                        pos = pos.checked_add(block_len)?;
                        if pos > bytes.len() {
                            break;
                        }
                    }
                }
                0x3B => break,
                _ => break,
            }
        }
        return (count > 1).then_some(count);
    }

    None
}

fn decode_raw_frames(bytes: &[u8]) -> Result<Vec<(u32, u32, Vec<u8>, u32)>, String> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        let decoder = GifDecoder::new(Cursor::new(bytes))
            .map_err(|e| format!("GIF animation decode failed: {e}"))?;
        return collect_animation_frames(decoder);
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let decoder = PngDecoder::new(Cursor::new(bytes))
            .map_err(|e| format!("PNG decode failed: {e}"))?;
        if decoder.is_apng().unwrap_or(false) {
            let apng = decoder
                .apng()
                .map_err(|e| format!("APNG decode failed: {e}"))?;
            return collect_animation_frames(apng);
        }
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let decoder = WebPDecoder::new(Cursor::new(bytes))
            .map_err(|e| format!("WebP animation decode failed: {e}"))?;
        if decoder.has_animation() {
            return collect_animation_frames(decoder);
        }
    }

    // Fallback: single static frame wrapped as 1-frame animation.
    let single = crate::multichannel::decode_image_bytes(bytes)?;
    Ok(vec![(
        single.width,
        single.height,
        single.rgba.to_vec(),
        DEFAULT_FALLBACK_DELAY_MS,
    )])
}

fn collect_animation_frames<'a, D: AnimationDecoder<'a>>(
    decoder: D,
) -> Result<Vec<(u32, u32, Vec<u8>, u32)>, String> {
    let mut out = Vec::new();
    for frame_res in decoder.into_frames().take(MAX_ANIMATION_FRAMES) {
        let frame = frame_res.map_err(|e| format!("Animation frame decode failed: {e}"))?;
        let delay_ms = normalize_frame_delay_ms(frame.delay());
        let buf = frame.into_buffer();
        let (w, h) = buf.dimensions();
        if w == 0 || h == 0 {
            continue;
        }
        out.push((w, h, buf.into_raw(), delay_ms));
    }
    if out.is_empty() {
        return Err("Animation contains no readable frames".to_string());
    }
    Ok(out)
}

/// Decodes a multi-frame animation (GIF, Animated WebP, or APNG) into RGBA frames,
/// downsampling uniformly if the decoded RGBA footprint exceeds [`MAX_ANIMATION_DECODED_BYTES`].
pub fn decode_animation_bytes(bytes: &[u8]) -> Result<DecodedAnimation, String> {
    let raw_frames = decode_raw_frames(bytes)?;
    let (src_w, src_h) = (raw_frames[0].0, raw_frames[0].1);
    let frame_count = raw_frames.len();
    let per_frame_bytes = (src_w as usize)
        .saturating_mul(src_h as usize)
        .saturating_mul(4);
    let total_bytes = per_frame_bytes.saturating_mul(frame_count);

    let (target_w, target_h, downsampled) =
        if total_bytes > MAX_ANIMATION_DECODED_BYTES && per_frame_bytes > 0 {
            let scale = (MAX_ANIMATION_DECODED_BYTES as f64 / total_bytes as f64).sqrt();
            let tw = ((src_w as f64 * scale).floor() as u32).clamp(1, src_w);
            let th = ((src_h as f64 * scale).floor() as u32).clamp(1, src_h);
            (tw, th, tw < src_w || th < src_h)
        } else {
            (src_w, src_h, false)
        };

    let mut frames = Vec::with_capacity(frame_count);
    let mut total_duration_ms = 0u64;
    for (fw, fh, rgba, delay_ms) in raw_frames {
        let final_rgba = if fw == target_w && fh == target_h {
            Arc::<[u8]>::from(rgba)
        } else {
            let resized =
                crate::alpha::resize_rgba_premultiplied(
                    &rgba,
                    fw,
                    fh,
                    target_w,
                    target_h,
                    image::imageops::FilterType::Triangle,
                )
                    .ok_or_else(|| "Animation frame resize failed".to_string())?;
            Arc::<[u8]>::from(resized)
        };
        total_duration_ms = total_duration_ms.saturating_add(u64::from(delay_ms));
        frames.push(DecodedAnimationFrame {
            rgba: final_rgba,
            delay_ms,
        });
    }

    Ok(DecodedAnimation {
        width: target_w,
        height: target_h,
        source_width: src_w,
        source_height: src_h,
        frames,
        total_duration_ms,
        downsampled,
    })
}

/// Decodes a single frame at full native resolution (clamping out-of-range indices to the
/// last available frame). Used for Extract Still Frame and headless raster export.
pub fn decode_animation_frame_rgba(bytes: &[u8], frame_index: usize) -> Result<DecodedImage, String> {
    let raw_frames = decode_raw_frames(bytes)?;
    let clamped = frame_index.min(raw_frames.len().saturating_sub(1));
    let (w, h, rgba, _) = raw_frames
        .into_iter()
        .nth(clamped)
        .ok_or_else(|| "Animation frame out of range".to_string())?;
    Ok(DecodedImage::new_rgba(w, h, Arc::<[u8]>::from(rgba)))
}

/// Decodes `frame_index` at full native resolution and encodes it as PNG bytes.
/// Returns `(png_bytes, width, height)`.
pub fn encode_animation_frame_png(
    bytes: &[u8],
    frame_index: usize,
) -> Result<(Vec<u8>, u32, u32), String> {
    let decoded = decode_animation_frame_rgba(bytes, frame_index)?;
    let png = RasterFormat::Png.encode_rgba(decoded.width, decoded.height, &decoded.rgba)?;
    Ok((png, decoded.width, decoded.height))
}

fn prepare_animation_for_gpu(
    bytes: &[u8],
    cancel: &AtomicBool,
) -> Result<PreparedAnimation, String> {
    let decoded = decode_animation_bytes(bytes)?;
    let mut frames = Vec::with_capacity(decoded.frames.len());
    let mut edge_pad = 0u32;

    for frame in &decoded.frames {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".to_string());
        }
        let bgra = crate::alpha::rgba_to_gpu_bgra(decoded.width, decoded.height, &frame.rgba)
            .ok_or_else(|| "Invalid animation RGBA buffer".to_string())?;
        let (pw, ph, padded) =
            crate::alpha::pad_bgra_edge_clamp(decoded.width, decoded.height, &bgra)
                .ok_or_else(|| "Invalid animation BGRA buffer".to_string())?;
        if pw > decoded.width && ph > decoded.height {
            edge_pad = crate::alpha::GPU_IMAGE_EDGE_PAD;
        }
        frames.push(PreparedAnimationFrame {
            padded_width: pw,
            padded_height: ph,
            padded_bgra: padded,
            delay_ms: frame.delay_ms,
        });
    }

    Ok(PreparedAnimation {
        width: decoded.width,
        height: decoded.height,
        source_width: decoded.source_width,
        source_height: decoded.source_height,
        edge_pad,
        frames,
        total_duration_ms: decoded.total_duration_ms,
        downsampled: decoded.downsampled,
    })
}

enum AnimSlot {
    Queued { cancel: Arc<AtomicBool> },
    Decoding { cancel: Arc<AtomicBool> },
    Ready { prepared: Option<PreparedAnimation> },
    Failed(#[allow(dead_code)] String),
}

struct AnimJob {
    id: AssetId,
    bytes: Arc<[u8]>,
    cancel: Arc<AtomicBool>,
}

enum AnimEvent {
    Started(AssetId),
    Finished {
        id: AssetId,
        result: Result<PreparedAnimation, String>,
    },
    Cancelled(AssetId),
}

#[derive(Default)]
struct AnimQueueState {
    queue: VecDeque<AnimJob>,
    shutdown: bool,
}

/// Bounded background worker pool decoding multi-frame animated images into
/// pre-swizzled, edge-clamped BGRA frames keyed by [`AssetId`].
pub struct AnimationDecodeCache {
    slots: HashMap<AssetId, AnimSlot>,
    shared: Arc<(Mutex<AnimQueueState>, Condvar)>,
    rx: Receiver<AnimEvent>,
    tx: mpsc::Sender<AnimEvent>,
    workers: Vec<JoinHandle<()>>,
}

impl Default for AnimationDecodeCache {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimationDecodeCache {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            slots: HashMap::new(),
            shared: Arc::new((Mutex::new(AnimQueueState::default()), Condvar::new())),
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
            .unwrap_or(1)
            .clamp(1, 2);
        self.workers.reserve(count);
        for idx in 0..count {
            let shared = Arc::clone(&self.shared);
            let tx = self.tx.clone();
            let handle = std::thread::Builder::new()
                .name(format!("duckx-anim-decode-{idx}"))
                .spawn(move || anim_worker_loop(&shared, &tx))
                .expect("spawn anim decode worker");
            self.workers.push(handle);
        }
    }

    pub fn request(&mut self, id: AssetId, bytes: Arc<[u8]>, front: bool) {
        if self.slots.contains_key(&id) {
            if front && matches!(self.slots.get(&id), Some(AnimSlot::Queued { .. })) {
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
        let cancel = Arc::new(AtomicBool::new(false));
        self.slots.insert(
            id,
            AnimSlot::Queued {
                cancel: Arc::clone(&cancel),
            },
        );
        let job = AnimJob { id, bytes, cancel };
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

    pub fn poll(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(AnimEvent::Started(id)) => {
                    if let Some(AnimSlot::Queued { cancel }) = self.slots.remove(&id) {
                        self.slots.insert(id, AnimSlot::Decoding { cancel });
                    }
                }
                Ok(AnimEvent::Finished { id, result }) => {
                    let is_cancelled = match self.slots.get(&id) {
                        None => true,
                        Some(AnimSlot::Queued { cancel } | AnimSlot::Decoding { cancel }) => {
                            cancel.load(Ordering::Relaxed)
                        }
                        Some(AnimSlot::Ready { .. } | AnimSlot::Failed(_)) => false,
                    };
                    if is_cancelled {
                        self.slots.remove(&id);
                        continue;
                    }
                    let slot = match result {
                        Ok(prepared) => AnimSlot::Ready {
                            prepared: Some(prepared),
                        },
                        Err(err) => AnimSlot::Failed(err),
                    };
                    self.slots.insert(id, slot);
                }
                Ok(AnimEvent::Cancelled(id)) => {
                    self.slots.remove(&id);
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
    }

    pub fn take_prepared(&mut self, id: AssetId) -> Option<PreparedAnimation> {
        match self.slots.get_mut(&id) {
            Some(AnimSlot::Ready { prepared }) => prepared.take(),
            _ => None,
        }
    }

    pub fn state(&self, id: AssetId) -> Option<DecodeState> {
        match self.slots.get(&id)? {
            AnimSlot::Queued { .. } => Some(DecodeState::Queued),
            AnimSlot::Decoding { .. } => Some(DecodeState::Decoding),
            AnimSlot::Ready { .. } => Some(DecodeState::Ready),
            AnimSlot::Failed(_) => Some(DecodeState::Failed),
        }
    }

    pub fn pending(&self) -> bool {
        self.slots
            .values()
            .any(|slot| matches!(slot, AnimSlot::Queued { .. } | AnimSlot::Decoding { .. }))
    }

    pub fn cancel(&mut self, id: AssetId) -> bool {
        let removed = match self.slots.get(&id) {
            Some(AnimSlot::Queued { cancel } | AnimSlot::Decoding { cancel }) => {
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

    pub fn retain_live(&mut self, live: &HashSet<AssetId>) {
        let stale: Vec<AssetId> = self
            .slots
            .keys()
            .copied()
            .filter(|id| !live.contains(id))
            .collect();
        for id in stale {
            if !self.cancel(id) {
                self.slots.remove(&id);
            }
        }
    }

    pub fn clear(&mut self) {
        let keys: Vec<AssetId> = self.slots.keys().copied().collect();
        for id in keys {
            if !self.cancel(id) {
                self.slots.remove(&id);
            }
        }
    }
}

impl Drop for AnimationDecodeCache {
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

fn anim_worker_loop(
    shared: &Arc<(Mutex<AnimQueueState>, Condvar)>,
    tx: &mpsc::Sender<AnimEvent>,
) {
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
            let _ = tx.send(AnimEvent::Cancelled(job.id));
            continue;
        }
        let _ = tx.send(AnimEvent::Started(job.id));
        let result = prepare_animation_for_gpu(&job.bytes, &job.cancel);
        if job.cancel.load(Ordering::Relaxed) {
            let _ = tx.send(AnimEvent::Cancelled(job.id));
            continue;
        }
        let _ = tx.send(AnimEvent::Finished { id: job.id, result });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba, RgbaImage};
    use std::time::{Duration, Instant};

    fn make_two_frame_gif() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            let f1 = Frame::from_parts(
                RgbaImage::from_pixel(4, 3, Rgba([255, 0, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(80, 1),
            );
            let f2 = Frame::from_parts(
                RgbaImage::from_pixel(4, 3, Rgba([0, 0, 255, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(120, 1),
            );
            enc.encode_frames([f1, f2]).expect("encode 2-frame gif");
        }
        out
    }

    #[test]
    fn decodes_multi_frame_gif_and_extracts_specific_still_frame() {
        let gif = make_two_frame_gif();
        assert!(duckx_core::is_animated_image_bytes(&gif));
        assert_eq!(inspect_animation_frame_count(&gif), Some(2));

        let decoded = decode_animation_bytes(&gif).expect("decode gif animation");
        assert_eq!((decoded.width, decoded.height), (4, 3));
        assert_eq!(decoded.frames.len(), 2);
        assert_eq!(decoded.frames[0].delay_ms, 80);
        assert_eq!(decoded.frames[1].delay_ms, 120);
        assert_eq!(decoded.total_duration_ms, 200);
        assert_eq!(&decoded.frames[0].rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&decoded.frames[1].rgba[0..4], &[0, 0, 255, 255]);

        let (png, w, h) = encode_animation_frame_png(&gif, 1).expect("encode frame 1 png");
        assert_eq!((w, h), (4, 3));
        let still = crate::decode_image_bytes(&png).expect("decode extracted png");
        assert_eq!(&still.rgba[0..4], &[0, 0, 255, 255]);
    }

    #[test]
    fn animation_decode_cache_prepares_bgra_frames_on_worker() {
        let gif: Arc<[u8]> = Arc::from(make_two_frame_gif().into_boxed_slice());
        let id = duckx_core::content_digest(&gif);
        let mut cache = AnimationDecodeCache::new();
        cache.request(id, gif, true);

        let start = Instant::now();
        while cache.state(id) != Some(DecodeState::Ready) {
            cache.poll();
            if start.elapsed() > Duration::from_secs(3) {
                panic!("animation decode timed out");
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let prepared = cache.take_prepared(id).expect("prepared animation");
        assert_eq!(prepared.frames.len(), 2);
        assert_eq!(prepared.edge_pad, crate::GPU_IMAGE_EDGE_PAD);
        assert_eq!(prepared.frames[0].padded_width, 6);
        assert_eq!(prepared.frames[0].padded_height, 5);
    }

    #[test]
    fn normalize_delay_clamps_zero_and_sub_10ms_to_browser_default() {
        assert_eq!(
            normalize_frame_delay_ms(Delay::from_numer_denom_ms(0, 1)),
            DEFAULT_FALLBACK_DELAY_MS
        );
        assert_eq!(
            normalize_frame_delay_ms(Delay::from_numer_denom_ms(10, 1)),
            DEFAULT_FALLBACK_DELAY_MS
        );
        assert_eq!(
            normalize_frame_delay_ms(Delay::from_numer_denom_ms(12, 1)),
            MIN_FRAME_DELAY_MS
        );
        assert_eq!(
            normalize_frame_delay_ms(Delay::from_numer_denom_ms(50, 1)),
            50
        );
    }
}
