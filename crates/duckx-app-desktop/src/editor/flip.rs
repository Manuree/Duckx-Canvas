//! Flip Horizontal / Flip Vertical for image objects.
//!
//! Decode, mirror, and re-encode run on a background thread. One selection
//! shares a single undo step, applied when every image in that batch finishes.

use std::sync::Arc;
use std::thread;

use duckx_render::DecodedImage;
use gpui_duckx::ProgressBar;
use image::imageops;

use super::output_place::encode_rgba_png;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlipAxis {
    Horizontal,
    Vertical,
}

impl FlipAxis {
    fn label(self) -> &'static str {
        match self {
            FlipAxis::Horizontal => "Flipping horizontally…",
            FlipAxis::Vertical => "Flipping vertically…",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            FlipAxis::Horizontal => "flip-horizontal",
            FlipAxis::Vertical => "flip-vertical",
        }
    }
}

struct FlipJob {
    id: ObjectId,
    axis: FlipAxis,
    batch: u64,
    anim: f32,
    receiver: mpsc::Receiver<Result<Vec<u8>, &'static str>>,
    outcome: Option<Result<Vec<u8>, &'static str>>,
}

#[derive(Default)]
pub(super) struct FlipRuntime {
    jobs: Vec<FlipJob>,
    next_batch: u64,
    pump: bool,
}

pub(super) fn flip_encoded(
    bytes: &[u8],
    decoded: Option<&DecodedImage>,
    axis: FlipAxis,
) -> Result<Vec<u8>, &'static str> {
    let owned_decoded;
    let decoded_ref = match decoded {
        Some(d) => d,
        None => {
            owned_decoded = duckx_render::decode_image_bytes(bytes)
                .map_err(|_| "Flip failed: image could not be opened")?;
            &owned_decoded
        }
    };
    let mut image = image::RgbaImage::from_raw(
        decoded_ref.width,
        decoded_ref.height,
        decoded_ref.rgba.as_ref().to_vec(),
    )
    .ok_or("Flip failed: image could not be opened")?;
    match axis {
        FlipAxis::Horizontal => imageops::flip_horizontal_in_place(&mut image),
        FlipAxis::Vertical => imageops::flip_vertical_in_place(&mut image),
    }
    if decoded_ref.extra_channels.is_empty() {
        return encode_rgba_png(image.width(), image.height(), image.as_raw())
            .ok_or("Flip failed: output could not be saved");
    }
    let w = image.width();
    let h = image.height();
    let mut extra_channels = Vec::with_capacity(decoded_ref.extra_channels.len());
    for ch in &decoded_ref.extra_channels {
        let Some(mut gray) = image::GrayImage::from_raw(w, h, ch.data.to_vec()) else {
            return Err("Flip failed: invalid extra channel");
        };
        match axis {
            FlipAxis::Horizontal => imageops::flip_horizontal_in_place(&mut gray),
            FlipAxis::Vertical => imageops::flip_vertical_in_place(&mut gray),
        }
        extra_channels.push(duckx_render::ExtraChannel {
            name: ch.name.clone(),
            data: Arc::<[u8]>::from(gray.into_raw()),
        });
    }
    let out = DecodedImage {
        width: w,
        height: h,
        rgba: Arc::<[u8]>::from(image.into_raw()),
        extra_channels,
    };
    duckx_render::encode_tiff(&out).map_err(|_| "Flip failed: output could not be saved")
}

impl Editor {
    pub(crate) fn cancel_flips(&mut self) {
        self.flips.jobs.clear();
    }

    pub(crate) fn flip_image_horizontal(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flip_images(vec![id], FlipAxis::Horizontal, true, window, cx);
    }

    pub(crate) fn flip_image_vertical(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flip_images(vec![id], FlipAxis::Vertical, true, window, cx);
    }

    pub(crate) fn flip_selected_images_horizontal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.selected_image_ids_for_bento();
        self.flip_images(ids, FlipAxis::Horizontal, false, window, cx);
    }

    pub(crate) fn flip_selected_images_vertical(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.selected_image_ids_for_bento();
        self.flip_images(ids, FlipAxis::Vertical, false, window, cx);
    }

    fn flip_images(
        &mut self,
        ids: Vec<ObjectId>,
        axis: FlipAxis,
        warn: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut prepared = Vec::new();
        let mut warned = false;
        for id in ids {
            if self.flips.jobs.iter().any(|job| job.id == id) {
                if warn && !warned {
                    self.show_toast(
                        SnackbarKind::Warning,
                        "Flip already in progress for this image",
                        cx,
                    );
                    warned = true;
                }
                continue;
            }
            let Some(Payload::Image(image)) = self.session.document().object_payload(id) else {
                continue;
            };
            let Some(bytes) = self.session.document().asset_bytes(image.asset) else {
                if warn && !warned {
                    self.show_toast(
                        SnackbarKind::Error,
                        "Flip failed: image could not be opened",
                        cx,
                    );
                    warned = true;
                }
                continue;
            };
            let decoded = self.images.decoded(image.asset).cloned();
            prepared.push((id, bytes, decoded));
        }
        if prepared.is_empty() {
            return;
        }

        let batch = self.flips.next_batch;
        self.flips.next_batch = self.flips.next_batch.wrapping_add(1);
        for (id, bytes, decoded) in prepared {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(flip_encoded(bytes.as_ref(), decoded.as_ref(), axis));
            });
            self.flips.jobs.push(FlipJob {
                id,
                axis,
                batch,
                anim: 0.0,
                receiver: rx,
                outcome: None,
            });
        }
        self.ensure_flip_pump(window, cx);
        cx.notify();
    }

    fn ensure_flip_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flips.pump {
            return;
        }
        self.flips.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let stop = this
                    .update(async_cx, |this, cx| {
                        this.poll_flips(cx);
                        if this.flips.jobs.is_empty() {
                            this.flips.pump = false;
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(true);
                if stop {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_flips(&mut self, cx: &mut Context<Self>) {
        for job in &mut self.flips.jobs {
            job.anim = (job.anim + 0.08) % 1.0;
            if job.outcome.is_some() {
                continue;
            }
            job.outcome = match job.receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("Flip failed: image could not be opened"))
                }
            };
        }

        let mut batches = Vec::new();
        for job in &self.flips.jobs {
            if !batches.contains(&job.batch) {
                batches.push(job.batch);
            }
        }
        for batch in batches {
            let ready = self
                .flips
                .jobs
                .iter()
                .filter(|job| job.batch == batch)
                .all(|job| job.outcome.is_some());
            if ready {
                self.commit_flip_batch(batch, cx);
            }
        }
        cx.notify();
    }

    fn commit_flip_batch(&mut self, batch: u64, cx: &mut Context<Self>) {
        if self.session.active_modal().is_some() {
            return;
        }
        let mut pending = Vec::new();
        let mut rest = Vec::new();
        for job in self.flips.jobs.drain(..) {
            if job.batch == batch {
                pending.push(job);
            } else {
                rest.push(job);
            }
        }
        self.flips.jobs = rest;

        let mut items = Vec::new();
        let mut error = None;
        for job in pending {
            match job.outcome {
                Some(Ok(bytes)) => items.push((job.id, bytes)),
                Some(Err(message)) => error = error.or(Some(message)),
                None => {}
            }
        }
        if items.is_empty() {
            if let Some(message) = error {
                self.show_toast(SnackbarKind::Error, message, cx);
            }
            return;
        }
        match self.session.exec(ReplaceImageBytes {
            items: items.into_iter().map(Into::into).collect(),
        }) {
            OpResult::Done(_) => {
                if let Some(message) = error {
                    self.show_toast(SnackbarKind::Error, message, cx);
                }
            }
            OpResult::Rejected(OpReject::PollFailed) => {
                if let Some(message) = error {
                    self.show_toast(SnackbarKind::Error, message, cx);
                }
            }
            OpResult::Rejected(_) => {
                self.show_toast(
                    SnackbarKind::Error,
                    "Flip failed: output could not be saved",
                    cx,
                );
            }
        }
    }

    pub(super) fn flip_progress_overlay(
        &self,
        theme: &Theme,
        density: Density,
    ) -> Option<AnyElement> {
        if self.flips.jobs.is_empty() {
            return None;
        }
        let viewport = self.session.context().viewport();
        let gap = theme.frame.gap(FrameTier::Medium);
        let mut layer = div().absolute().inset_0();
        let mut any = false;
        for job in &self.flips.jobs {
            let Some(aabb) = self.session.document().world_aabb(job.id) else {
                continue;
            };
            any = true;
            let min = viewport.world_to_screen(aabb.min);
            let max = viewport.world_to_screen(aabb.max);
            let left = min.x.min(max.x);
            let bottom = min.y.max(max.y);
            let width = (max.x - min.x).abs().max(1.0);
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(bottom + gap))
                    .w(px(width))
                    .child(
                        Frame::small()
                            .transparent()
                            .col()
                            .theme(theme.clone())
                            .density(density)
                            .child(
                                ProgressBar::indeterminate(job.anim)
                                    .width(px(width))
                                    .theme(theme.clone())
                                    .density(density),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(gap))
                                    .child(
                                        Icon::new(job.axis.icon())
                                            .size(px(density.sizes().icon_small))
                                            .color(theme.accent)
                                            .theme(theme.clone()),
                                    )
                                    .child(
                                        UiText::new(job.axis.label())
                                            .xs()
                                            .secondary()
                                            .theme(theme.clone())
                                            .density(density),
                                    ),
                            ),
                    ),
            );
        }
        if !any {
            return None;
        }
        Some(layer.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::FlipAxis;
    use super::flip_encoded;

    #[test]
    fn flip_horizontal_swaps_columns() {
        let rgba = [
            255, 0, 0, 255, // red
            0, 255, 0, 255, // green
        ];
        let png = super::encode_rgba_png(2, 1, &rgba).expect("png");
        let flipped = flip_encoded(&png, None, FlipAxis::Horizontal).expect("flip");
        let image = image::load_from_memory(&flipped)
            .expect("decode")
            .to_rgba8();
        assert_eq!(image.get_pixel(0, 0).0, [0, 255, 0, 255]);
        assert_eq!(image.get_pixel(1, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn flip_vertical_swaps_rows() {
        let rgba = [
            255, 0, 0, 255, // red
            0, 0, 255, 255, // blue
        ];
        let png = super::encode_rgba_png(1, 2, &rgba).expect("png");
        let flipped = flip_encoded(&png, None, FlipAxis::Vertical).expect("flip");
        let image = image::load_from_memory(&flipped)
            .expect("decode")
            .to_rgba8();
        assert_eq!(image.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(image.get_pixel(0, 1).0, [255, 0, 0, 255]);
    }
}
