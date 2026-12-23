//! Multi-frame GPU texture cache and viewport-aware playback clock for
//! [`duckx_core::Payload::AnimatedImage`] assets.
//!
//! Decoding and RGBA->BGRA swizzle + edge-clamp padding run on the bounded worker pool
//! inside `duckx_render::AnimationDecodeCache`. This module builds GPUI multi-frame
//! `RenderImage`s (frame-budgeted per render tick) and advances playback clocks ONLY for
//! animated objects currently intersecting the viewport.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use duckx_core::{AssetId, Document, ObjectId, Payload};
use duckx_render::{AnimationDecodeCache, DecodeState, PreparedAnimation};
use gpui::{RenderImage, Window};
use image::{Frame as ImageFrame, ImageBuffer, Rgba};
use smallvec::SmallVec;

/// Maximum newly-decoded animations converted into GPUI `RenderImage`s per render tick.
const MAX_ANIM_UPLOADS_PER_FRAME: usize = 1;
/// Maximum delta time applied in a single tick (avoids fast-forwarding after sleep/tab switch).
const MAX_TICK_DT_MS: f64 = 250.0;
/// Lower bound on wakeup delay (caps wakeup cadence to ~60 Hz).
const MIN_WAKE_MS: u64 = 16;
/// Upper bound on wakeup delay for long frame durations.
const MAX_WAKE_MS: u64 = 500;

struct UploadedAnimation {
    image: Arc<RenderImage>,
    delays_ms: Vec<u32>,
    edge_pad: u32,
    source_width: u32,
    source_height: u32,
    downsampled: bool,
}

struct PlaybackClock {
    asset: AssetId,
    frame_index: usize,
    elapsed_ms: f64,
    last_tick: Instant,
}

pub struct AnimatedImageGallery {
    decode: AnimationDecodeCache,
    gpu: HashMap<AssetId, UploadedAnimation>,
    clocks: HashMap<ObjectId, PlaybackClock>,
    live_assets: HashSet<AssetId>,
    live_assets_epoch: Option<u64>,
}

impl std::fmt::Debug for AnimatedImageGallery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnimatedImageGallery")
            .field("uploaded", &self.gpu.len())
            .field("clocks", &self.clocks.len())
            .finish()
    }
}

impl Default for AnimatedImageGallery {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimatedImageGallery {
    pub fn new() -> Self {
        Self {
            decode: AnimationDecodeCache::new(),
            gpu: HashMap::new(),
            clocks: HashMap::new(),
            live_assets: HashSet::new(),
            live_assets_epoch: None,
        }
    }

    pub fn invalidate_sync_cache(&mut self) {
        self.live_assets_epoch = None;
        self.clocks.clear();
    }

    pub fn frame_count(&self, asset: AssetId) -> Option<usize> {
        self.gpu.get(&asset).map(|a| a.delays_ms.len())
    }

    pub fn source_dimensions(&self, asset: AssetId) -> Option<(u32, u32)> {
        self.gpu
            .get(&asset)
            .map(|a| (a.source_width, a.source_height))
    }

    pub fn is_downsampled(&self, asset: AssetId) -> bool {
        self.gpu.get(&asset).is_some_and(|a| a.downsampled)
    }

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

    pub fn render_image(&self, asset: AssetId) -> Option<Arc<RenderImage>> {
        self.gpu.get(&asset).map(|a| Arc::clone(&a.image))
    }

    /// Returns `(texture, active_frame_index, edge_pad)` for painting `id` on the canvas.
    pub fn frame_for_object(
        &self,
        id: ObjectId,
        asset: AssetId,
        fallback_frame: u32,
    ) -> Option<(Arc<RenderImage>, usize, u32)> {
        let uploaded = self.gpu.get(&asset)?;
        let count = uploaded.delays_ms.len().max(1);
        let frame_index = self
            .clocks
            .get(&id)
            .filter(|clock| clock.asset == asset)
            .map(|clock| clock.frame_index)
            .unwrap_or(fallback_frame as usize)
            % count;
        Some((Arc::clone(&uploaded.image), frame_index, uploaded.edge_pad))
    }

    /// Returns the active 0-based frame index currently displayed for `id`.
    pub fn active_frame_index(&self, id: ObjectId, asset: AssetId, fallback_frame: u32) -> usize {
        let count = self.frame_count(asset).unwrap_or(1).max(1);
        self.clocks
            .get(&id)
            .filter(|clock| clock.asset == asset)
            .map(|clock| clock.frame_index)
            .unwrap_or(fallback_frame as usize)
            % count
    }

    /// Immediately aligns the runtime playback clock for `id` to `frame_index`
    /// (called when the user pauses, steps, or scrubs to a frame).
    pub fn sync_clock_to_frame(&mut self, id: ObjectId, asset: AssetId, frame_index: usize) {
        let count = self.frame_count(asset).unwrap_or(1).max(1);
        let clamped = frame_index % count;
        self.clocks.insert(
            id,
            PlaybackClock {
                asset,
                frame_index: clamped,
                elapsed_ms: 0.0,
                last_tick: Instant::now(),
            },
        );
    }

    /// Polls background animation decodes, drops stale GPU textures, and uploads ready
    /// multi-frame textures within a per-frame budget.
    ///
    /// Returns `true` while decode jobs or pending uploads remain.
    pub fn sync(
        &mut self,
        window: &mut Window,
        document: &Document,
        doc_epoch: u64,
        modal_active: bool,
        visible_assets: &HashSet<AssetId>,
    ) -> bool {
        self.decode.poll();
        if modal_active || self.live_assets_epoch != Some(doc_epoch) {
            let mut live: HashSet<AssetId> = HashSet::new();
            let mut live_ids: HashSet<ObjectId> = HashSet::new();
            for (id, object) in document.iter_objects() {
                if let Some(Payload::AnimatedImage(anim)) = document.payload_ref(object.payload()) {
                    live.insert(anim.asset);
                    live_ids.insert(id);
                }
            }
            self.drop_stale(window, &live);
            self.clocks.retain(|id, _| live_ids.contains(id));
            self.live_assets = live;
            self.live_assets_epoch = (!modal_active).then_some(doc_epoch);
        }

        if !self.decode.pending()
            && self.live_assets.iter().all(|id| {
                self.gpu.contains_key(id) || self.decode.state(*id) == Some(DecodeState::Failed)
            })
        {
            return false;
        }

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
            self.decode.request(id, bytes, visible_assets.contains(&id));
        }

        let mut uploads_left = MAX_ANIM_UPLOADS_PER_FRAME;
        let mut pending_upload = false;
        for &id in &ordered_live {
            if self.gpu.contains_key(&id) || self.decode.state(id) != Some(DecodeState::Ready) {
                continue;
            }
            if uploads_left == 0 {
                pending_upload = true;
                break;
            }
            if let Some(prepared) = self.decode.take_prepared(id)
                && let Some(uploaded) = upload_prepared_animation(prepared)
            {
                self.gpu.insert(id, uploaded);
                uploads_left -= 1;
            }
        }

        self.decode.pending() || pending_upload
    }

    /// Advances playback clocks ONLY for visible animated objects and returns the duration
    /// until the earliest next frame change (or `None` when no visible animation is playing).
    pub fn advance_visible(
        &mut self,
        now: Instant,
        visible: &[(ObjectId, AssetId, bool, u32)],
    ) -> Option<Duration> {
        let mut next_due_ms: Option<u64> = None;

        for &(id, asset, playing, saved_frame) in visible {
            let Some(uploaded) = self.gpu.get(&asset) else {
                continue;
            };
            let count = uploaded.delays_ms.len();
            if count == 0 {
                continue;
            }

            if !playing || count == 1 {
                let frame_index = (saved_frame as usize) % count;
                self.clocks.insert(
                    id,
                    PlaybackClock {
                        asset,
                        frame_index,
                        elapsed_ms: 0.0,
                        last_tick: now,
                    },
                );
                continue;
            }

            let clock = self.clocks.entry(id).or_insert_with(|| PlaybackClock {
                asset,
                frame_index: (saved_frame as usize) % count,
                elapsed_ms: 0.0,
                last_tick: now,
            });
            if clock.asset != asset {
                clock.asset = asset;
                clock.frame_index = (saved_frame as usize) % count;
                clock.elapsed_ms = 0.0;
                clock.last_tick = now;
            }

            let dt_ms = (now
                .saturating_duration_since(clock.last_tick)
                .as_secs_f64()
                * 1000.0)
                .min(MAX_TICK_DT_MS);
            clock.last_tick = now;
            clock.elapsed_ms += dt_ms;

            // Advance across frame delays (bounded iterations for safety).
            for _ in 0..16 {
                let delay = f64::from(uploaded.delays_ms[clock.frame_index].max(16));
                if clock.elapsed_ms + 0.5 < delay {
                    break;
                }
                clock.elapsed_ms = (clock.elapsed_ms - delay).max(0.0);
                clock.frame_index = (clock.frame_index + 1) % count;
            }

            let cur_delay = f64::from(uploaded.delays_ms[clock.frame_index].max(16));
            let remaining = (cur_delay - clock.elapsed_ms).ceil().max(1.0) as u64;
            next_due_ms = Some(match next_due_ms {
                Some(prev) => prev.min(remaining),
                None => remaining,
            });
        }

        next_due_ms.map(|ms| Duration::from_millis(ms.clamp(MIN_WAKE_MS, MAX_WAKE_MS)))
    }

    fn drop_stale(&mut self, window: &mut Window, live: &HashSet<AssetId>) {
        let stale: Vec<AssetId> = self
            .gpu
            .keys()
            .copied()
            .filter(|id| !live.contains(id))
            .collect();
        for id in stale {
            if let Some(old) = self.gpu.remove(&id) {
                let _ = window.drop_image(old.image);
            }
        }
        self.decode.retain_live(live);
    }
}

fn upload_prepared_animation(prepared: PreparedAnimation) -> Option<UploadedAnimation> {
    if prepared.frames.is_empty() {
        return None;
    }
    let mut gpui_frames = SmallVec::<[ImageFrame; 1]>::with_capacity(prepared.frames.len());
    let mut delays_ms = Vec::with_capacity(prepared.frames.len());
    for frame in prepared.frames {
        let buffer = ImageBuffer::<Rgba<u8>, _>::from_raw(
            frame.padded_width,
            frame.padded_height,
            frame.padded_bgra,
        )?;
        gpui_frames.push(ImageFrame::new(buffer));
        delays_ms.push(frame.delay_ms);
    }
    Some(UploadedAnimation {
        image: Arc::new(RenderImage::new(gpui_frames)),
        delays_ms,
        edge_pad: prepared.edge_pad,
        source_width: prepared.source_width,
        source_height: prepared.source_height,
        downsampled: prepared.downsampled,
    })
}
