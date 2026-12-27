//! Place an Output Image result onto the canvas.
//!
//! The button arms a ghost of the current preview. The dropped object uses the
//! full-resolution bake. A click before that bake finishes locks the drop point.

use std::sync::Arc;
use std::time::Instant;

use duckx_core::{
    AddObject, ConnectSockets, NewObject, ObjectId, OpResult, Payload, SocketKey, Transform2D,
    Vec2,
};
use duckx_render::{DecodedImage, NodeJobLane};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};
use gpui_duckx::{ClampedImage, SnackbarKind, Theme, to_hsla};

use super::helpers::{centered_placement_bounds, fit_edge};
use super::nodes::{OutputImagePlace, PROCESS_PROMOTION_MS};
use super::{Editor, IMAGE_MAX};
use crate::tasks::TaskKind;

pub(super) fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() != expected {
        return None;
    }
    let image = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let mut png = std::io::Cursor::new(Vec::new());
    image
        .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
        .ok()?;
    Some(png.into_inner())
}

pub(super) fn output_place_layout(width: f32, height: f32, max_edge: f32) -> (f32, f32) {
    fit_edge(width, height, max_edge)
}

pub(super) fn output_place_origin(center: Vec2, width: f32, height: f32) -> Vec2 {
    Vec2::new(center.x - width * 0.5, center.y - height * 0.5)
}

impl Editor {
    fn output_place_preview_texture(&self, sink_id: ObjectId) -> Option<Arc<gpui::RenderImage>> {
        let sink = self.nodes.sinks.get(&sink_id)?;
        if let Some(preview) = sink.preview_image.clone() {
            return Some(preview);
        }
        let doc = self.session.document();
        for target_id in doc.connected_image_preview_targets(sink_id) {
            if let Some(Payload::Image(img)) = doc.object_payload(target_id)
                && let Some(uploaded) = self.images.uploaded(img.asset)
            {
                return Some(uploaded);
            }
        }
        let (pw, ph) = sink.preview_dims?;
        let rgba = sink.preview_rgba.as_ref()?;
        crate::images::upload_rgba(pw, ph, rgba)
    }

    pub(super) fn begin_output_image_place(
        &mut self,
        sink_id: ObjectId,
        screen: Vec2,
        connect_socket: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .nodes
            .output_place
            .as_ref()
            .is_some_and(|place| place.sink_id == sink_id)
        {
            self.cancel_output_image_place();
            cx.notify();
            return;
        }
        let Some(preview) = self.output_place_preview_texture(sink_id) else {
            self.show_toast(
                SnackbarKind::Warning,
                "Process the image before placing",
                cx,
            );
            return;
        };
        let sink = self.nodes.sinks.get(&sink_id).expect("sink exists");
        let (pixel_w, pixel_h) = sink.preview_dims.unwrap_or((1, 1));
        let (full_w, full_h) = sink.full_dims.unwrap_or((pixel_w, pixel_h));
        let rgba = sink.preview_rgba.clone();
        let extra_channels = sink.preview_extra_channels.clone();
        let (layout_w, layout_h) = output_place_layout(full_w as f32, full_h as f32, IMAGE_MAX);
        let pixels = if (pixel_w, pixel_h) == (full_w, full_h) {
            rgba.and_then(|buf| {
                let expected = (pixel_w as usize)
                    .checked_mul(pixel_h as usize)?
                    .checked_mul(4)?;
                (buf.len() == expected).then_some(DecodedImage {
                    width: pixel_w,
                    height: pixel_h,
                    rgba: buf,
                    extra_channels,
                })
            })
        } else {
            None
        };

        self.cancel_output_image_place();
        self.nodes.close_popovers();
        self.nodes.wire_cut = None;
        self.nodes.hovered_wire = None;
        self.nodes.flow.cancel();
        self.drag = None;
        self.placement_cursor = Some(screen);
        self.nodes.output_place = Some(OutputImagePlace {
            sink_id,
            preview,
            layout_w,
            layout_h,
            pixels,
            pending_screen: None,
            job: None,
            connect_socket,
        });
        if self
            .nodes
            .output_place
            .as_ref()
            .is_some_and(|place| place.pixels.is_none())
        {
            self.submit_sink_job(sink_id, NodeJobLane::Place, window, cx);
            let started = self
                .nodes
                .output_place
                .as_ref()
                .and_then(|place| place.job.as_ref())
                .is_some();
            if !started {
                self.cancel_output_image_place();
                self.show_toast(SnackbarKind::Warning, "Couldn't prepare the image", cx);
                return;
            }
        }
        cx.notify();
    }

    pub(super) fn cancel_output_image_place(&mut self) -> bool {
        let Some(place) = self.nodes.output_place.take() else {
            return false;
        };
        if let Some(job) = place.job {
            self.nodes.engine.cancel_job(job.job_id);
            if let Some(task_id) = job.task_id {
                self.tasks.mark_cancelled(task_id, None);
            }
        }
        true
    }

    /// Returns true when an armed place session consumed the click.
    pub(super) fn try_complete_output_image_place(
        &mut self,
        screen: Vec2,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.nodes.output_place.is_none() {
            return false;
        }
        self.complete_output_image_place(screen, cx);
        true
    }

    pub(super) fn complete_output_image_place(&mut self, screen: Vec2, cx: &mut Context<Self>) {
        self.menu = None;
        self.nodes.close_popovers();
        self.nodes.wire_cut = None;
        self.nodes.hovered_wire = None;
        let waiting = self
            .nodes
            .output_place
            .as_ref()
            .is_some_and(|place| place.pixels.is_none());
        if waiting {
            if let Some(place) = &mut self.nodes.output_place {
                place.pending_screen = Some(screen);
            }
            self.placement_cursor = Some(screen);
            cx.notify();
            return;
        }
        self.commit_output_place(screen, cx);
    }

    pub(super) fn output_image_place_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        let place = self.nodes.output_place.as_ref()?;
        let cursor = self.placement_cursor?;
        let zoom = self.session.context().viewport().zoom();
        let bounds =
            centered_placement_bounds(cursor, Vec2::new(place.layout_w, place.layout_h), zoom);
        let image = Arc::clone(&place.preview);
        let accent = to_hsla(theme.accent);
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .absolute()
                        .left(bounds.origin.x)
                        .top(bounds.origin.y)
                        .w(bounds.size.width)
                        .h(bounds.size.height)
                        .border_1()
                        .border_dashed()
                        .border_color(accent)
                        .overflow_hidden()
                        .child({
                            let edge_pad = crate::images::gpu_image_edge_pad(&image);
                            ClampedImage::new(image)
                                .edge_pad(edge_pad)
                                .object_fit(gpui::ObjectFit::Contain)
                                .opacity(0.92)
                        }),
                )
                .into_any_element(),
        )
    }

    pub(super) fn refresh_output_place_preview(&mut self) {
        let Some(place) = &self.nodes.output_place else {
            return;
        };
        let sink_id = place.sink_id;
        let Some(preview) = self.output_place_preview_texture(sink_id) else {
            self.cancel_output_image_place();
            return;
        };
        if let Some(place) = &mut self.nodes.output_place {
            place.preview = preview;
        }
    }

    pub(super) fn promote_output_place_job(&mut self, now: Instant) {
        let Some(place) = &mut self.nodes.output_place else {
            return;
        };
        let Some(job) = &mut place.job else {
            return;
        };
        if job.task_id.is_some()
            || now.duration_since(job.started_at)
                < std::time::Duration::from_millis(PROCESS_PROMOTION_MS)
        {
            return;
        }
        let (task_id, _) = self.tasks.start_with_icon(
            crate::tasks::TaskStart {
                kind: TaskKind::NodeCompute,
                icon: "cpu",
                title: job.title.clone(),
                detail: None,
                progress: None,
                cancellable: true,
            },
            Arc::clone(&job.cancel_flag),
        );
        job.task_id = Some(task_id);
    }

    pub(super) fn note_output_place_progress(
        &mut self,
        sink_id: ObjectId,
        job_id: u64,
        progress: f32,
        stage: String,
    ) {
        let Some(task_id) = self.nodes.output_place.as_ref().and_then(|place| {
            (place.sink_id == sink_id)
                .then_some(place.job.as_ref())
                .flatten()
                .filter(|job| job.job_id == job_id)
                .and_then(|job| job.task_id)
        }) else {
            return;
        };
        self.tasks
            .update_progress(task_id, Some(progress), Some(stage));
    }

    pub(super) fn finish_output_place_job(
        &mut self,
        sink_id: ObjectId,
        job_id: u64,
        image: DecodedImage,
        cx: &mut Context<Self>,
    ) {
        let pending = {
            let Some(place) = &mut self.nodes.output_place else {
                return;
            };
            if place.sink_id != sink_id {
                return;
            }
            let Some(job) = place.job.take() else {
                return;
            };
            if job.job_id != job_id {
                place.job = Some(job);
                return;
            }
            if let Some(task_id) = job.task_id {
                self.tasks.complete(task_id, None);
            }
            let (layout_w, layout_h) =
                output_place_layout(image.width as f32, image.height as f32, IMAGE_MAX);
            place.layout_w = layout_w;
            place.layout_h = layout_h;
            place.pixels = Some(image);
            place.pending_screen
        };
        if let Some(screen) = pending {
            self.commit_output_place(screen, cx);
        }
    }

    pub(super) fn note_output_place_cancelled(&mut self, sink_id: ObjectId, job_id: u64) {
        let Some(place) = &self.nodes.output_place else {
            return;
        };
        if place.sink_id != sink_id || place.job.as_ref().is_none_or(|job| job.job_id != job_id) {
            return;
        }
        if let Some(job) = self
            .nodes
            .output_place
            .as_mut()
            .and_then(|place| place.job.take())
            && let Some(task_id) = job.task_id
        {
            self.tasks.mark_cancelled(task_id, None);
        }
        if self
            .nodes
            .output_place
            .as_ref()
            .is_some_and(|place| place.pixels.is_none())
        {
            self.nodes.output_place = None;
        }
    }

    pub(super) fn fail_output_place_job(
        &mut self,
        sink_id: ObjectId,
        job_id: u64,
        error: String,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = &self.nodes.output_place else {
            return;
        };
        if place.sink_id != sink_id || place.job.as_ref().is_none_or(|job| job.job_id != job_id) {
            return;
        }
        let superseded = place
            .job
            .as_ref()
            .is_some_and(|job| job.cancel_flag.load(std::sync::atomic::Ordering::Relaxed));
        if let Some(job) = self
            .nodes
            .output_place
            .as_mut()
            .and_then(|place| place.job.take())
            && let Some(task_id) = job.task_id
        {
            if superseded {
                self.tasks.mark_cancelled(task_id, None);
            } else {
                self.tasks.fail(task_id, error.clone());
            }
        }
        if superseded {
            return;
        }
        self.nodes.output_place = None;
        self.show_toast(SnackbarKind::Error, error, cx);
    }

    pub(super) fn attach_output_place_job(&mut self, job: super::nodes::ActiveSinkJob) {
        let Some(place) = &mut self.nodes.output_place else {
            self.nodes.engine.cancel_job(job.job_id);
            if let Some(task_id) = job.task_id {
                self.tasks.mark_cancelled(task_id, None);
            }
            return;
        };
        if let Some(old) = place.job.replace(job) {
            self.nodes.engine.cancel_job(old.job_id);
            if let Some(task_id) = old.task_id {
                self.tasks.mark_cancelled(task_id, None);
            }
        }
    }

    fn commit_output_place(&mut self, screen: Vec2, cx: &mut Context<Self>) {
        let Some(place) = self.nodes.output_place.take() else {
            return;
        };
        let Some(pixels) = place.pixels else {
            self.nodes.output_place = Some(OutputImagePlace {
                pending_screen: Some(screen),
                ..place
            });
            return;
        };
        if let Some(job) = place.job {
            self.nodes.engine.cancel_job(job.job_id);
            if let Some(task_id) = job.task_id {
                self.tasks.mark_cancelled(task_id, None);
            }
        }
        let bytes = if !pixels.extra_channels.is_empty() {
            duckx_render::encode_tiff(&pixels).ok()
        } else {
            encode_rgba_png(pixels.width, pixels.height, &pixels.rgba)
        };
        let Some(bytes) = bytes else {
            self.show_toast(SnackbarKind::Error, "Couldn't prepare the image", cx);
            return;
        };
        let world = self.session.context().viewport().screen_to_world(screen);
        let origin = output_place_origin(world, place.layout_w, place.layout_h);
        let name = self
            .session
            .document()
            .object(place.sink_id)
            .map(|object| object.name().trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Output Image".to_string());
        match self.session.exec(AddObject {
            name,
            object: NewObject::Image {
                width: place.layout_w,
                height: place.layout_h,
                bytes,
            },
            transform: Transform2D {
                translation: origin,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            OpResult::Done(image_id) => {
                if place.connect_socket {
                    let _ = self.session.exec(ConnectSockets {
                        from_object: place.sink_id,
                        from_socket: SocketKey::IMAGE,
                        to_object: image_id,
                        to_socket: SocketKey::IMAGE,
                    });
                }
            }
            OpResult::Rejected(_) => {
                self.show_toast(SnackbarKind::Error, "Couldn't place the image", cx);
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_rgba_png_roundtrips_dimensions() {
        let rgba = [10, 20, 30, 255, 1, 2, 3, 128];
        let png = encode_rgba_png(2, 1, &rgba).expect("png");
        let image = image::load_from_memory(&png).expect("decode");
        assert_eq!(image.width(), 2);
        assert_eq!(image.height(), 1);
        let pixels = image.to_rgba8();
        assert_eq!(pixels.as_raw(), &rgba);
    }

    #[test]
    fn place_layout_fits_the_long_edge_and_centers_on_the_cursor() {
        let (width, height) = output_place_layout(422.0, 374.0, 320.0);
        assert!((width - 320.0).abs() < 0.01);
        assert!(height < 320.0);
        let origin = output_place_origin(Vec2::new(100.0, 50.0), width, height);
        assert!((origin.x - (100.0 - width * 0.5)).abs() < 0.01);
        assert!((origin.y - (50.0 - height * 0.5)).abs() < 0.01);
    }
}
