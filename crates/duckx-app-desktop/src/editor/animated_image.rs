//! Runtime state and UI actions for [`Payload::AnimatedImage`] objects:
//! viewport-aware animation scheduling, play/pause, frame stepping/scrubbing,
//! still-frame extraction to `Payload::Image`, opacity editing, and raw file saving.

use std::time::{Duration, Instant};

use crate::animated_images::AnimatedImageGallery;

use super::*;

pub(crate) struct AnimationUiState {
    pub(crate) gallery: AnimatedImageGallery,
    pump_gen: u64,
    next_wake_at: Option<Instant>,
}

impl AnimationUiState {
    pub(crate) fn new() -> Self {
        Self {
            gallery: AnimatedImageGallery::new(),
            pump_gen: 0,
            next_wake_at: None,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.pump_gen = self.pump_gen.wrapping_add(1);
        self.next_wake_at = None;
        self.gallery.invalidate_sync_cache();
    }
}

impl Editor {
    /// Schedules a single precision wakeup timer for visible playing animations.
    ///
    /// Keeps an already-scheduled timer if it will fire soon enough so frequent mouse
    /// motion or UI repaints never starve or drift animation playback.
    pub(crate) fn request_animation_pump(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let now = Instant::now();
        let target = now + delay;
        if let Some(existing) = self.animated.next_wake_at
            && existing > now
            && existing <= target + Duration::from_millis(2)
        {
            return;
        }
        self.animated.pump_gen = self.animated.pump_gen.wrapping_add(1);
        let pump_gen = self.animated.pump_gen;
        self.animated.next_wake_at = Some(target);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.animated.pump_gen == pump_gen {
                    this.animated.next_wake_at = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Toggles playback (`playing <-> paused`) on an animated image without creating an undo step.
    pub(crate) fn toggle_animated_image_playback(
        &mut self,
        id: ObjectId,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::AnimatedImage(anim)) = self.session.document().object_payload(id) else {
            return;
        };
        let active_frame =
            self.animated
                .gallery
                .active_frame_index(id, anim.asset, anim.current_frame);
        let next_playing = !anim.playing;
        let _ = self
            .session
            .set_animated_image_playback(id, next_playing, active_frame as u32);
        self.animated
            .gallery
            .sync_clock_to_frame(id, anim.asset, active_frame);
        cx.notify();
    }

    /// Pauses playback and steps the displayed frame by `delta` (`-1` or `+1`, wrapping).
    pub(crate) fn step_animated_image_frame(
        &mut self,
        id: ObjectId,
        delta: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::AnimatedImage(anim)) = self.session.document().object_payload(id) else {
            return;
        };
        let count = self
            .animated
            .gallery
            .frame_count(anim.asset)
            .unwrap_or(1)
            .max(1);
        let cur = self
            .animated
            .gallery
            .active_frame_index(id, anim.asset, anim.current_frame);
        let next = (cur as i64 + i64::from(delta)).rem_euclid(count as i64) as usize;
        let _ = self
            .session
            .set_animated_image_playback(id, false, next as u32);
        self.animated
            .gallery
            .sync_clock_to_frame(id, anim.asset, next);
        cx.notify();
    }

    /// Pauses playback and jumps to a 1-based frame number (`1..=frame_count`).
    pub(crate) fn set_animated_image_frame_1based(
        &mut self,
        id: ObjectId,
        frame_1based: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::AnimatedImage(anim)) = self.session.document().object_payload(id) else {
            return;
        };
        let count = self
            .animated
            .gallery
            .frame_count(anim.asset)
            .unwrap_or(1)
            .max(1);
        let zero_based = (frame_1based.round() as i64 - 1).clamp(0, (count - 1) as i64) as usize;
        let _ = self
            .session
            .set_animated_image_playback(id, false, zero_based as u32);
        self.animated
            .gallery
            .sync_clock_to_frame(id, anim.asset, zero_based);
        cx.notify();
    }

    /// Applies an undoable payload edit to selected [`Payload::AnimatedImage`] objects (e.g. opacity).
    pub(crate) fn edit_active_animated_image(
        &mut self,
        coalesce: bool,
        cx: &mut Context<Self>,
        mut edit: impl FnMut(&mut duckx_core::AnimatedImage),
    ) {
        let Some(ids) =
            self.uniform_selected_ids(|payload| matches!(payload, Payload::AnimatedImage(_)))
        else {
            return;
        };
        let mut updates = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(Payload::AnimatedImage(mut anim)) =
                self.session.document().object_payload(id)
            else {
                continue;
            };
            edit(&mut anim);
            updates.push((id, Payload::AnimatedImage(anim)));
        }
        if updates.is_empty() {
            return;
        }
        self.session.exec(ApplyPayloads {
            updates,
            transforms: Vec::new(),
            coalesce,
        });
        cx.notify();
    }

    /// Extracts the currently displayed frame of `id` at full native resolution as a new
    /// static [`Payload::Image`] placed beside the animated object in one undo step.
    pub(crate) fn extract_animated_image_frame(
        &mut self,
        id: ObjectId,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::AnimatedImage(anim)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(anim.asset) else {
            self.show_toast(SnackbarKind::Error, "Animation data missing", cx);
            return;
        };
        let frame_idx =
            self.animated
                .gallery
                .active_frame_index(id, anim.asset, anim.current_frame);
        let (png_bytes, _, _) = match duckx_render::encode_animation_frame_png(&bytes, frame_idx) {
            Ok(out) => out,
            Err(err) => {
                self.show_toast(
                    SnackbarKind::Error,
                    format!("Could not extract frame: {err}"),
                    cx,
                );
                return;
            }
        };

        let Some(obj) = self.session.document().object(id) else {
            return;
        };
        let base_name = obj.name().trim();
        let name = if base_name.is_empty() {
            format!("Frame {}", frame_idx + 1)
        } else {
            format!("{base_name} (Frame {})", frame_idx + 1)
        };
        let parent = obj.parent();
        let src_transform = obj.transform();
        let src_aabb = self
            .session
            .document()
            .world_aabb(id)
            .unwrap_or_else(|| src_transform.world_aabb(Vec2::new(anim.width, anim.height)));
        let next_transform = Transform2D {
            translation: Vec2::new(src_aabb.max.x + 24.0, src_aabb.min.y),
            rotation: 0.0,
            scale: src_transform.scale,
        };

        if let OpResult::Done(new_id) = self.session.exec(AddObject {
            name,
            object: NewObject::Image {
                width: anim.width,
                height: anim.height,
                bytes: png_bytes,
            },
            transform: next_transform,
            parent,
        }) {
            self.session.select_only(new_id);
            self.show_toast(
                SnackbarKind::Success,
                format!("Extracted frame {} as image", frame_idx + 1),
                cx,
            );
            cx.notify();
        }
    }
}
