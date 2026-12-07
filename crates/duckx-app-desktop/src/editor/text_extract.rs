//! Extract Text for image objects.
//!
//! Local OCR via `ocrs` runs on a background thread. The `.rten` models are
//! downloaded once into the app config directory and reused offline. Recognized
//! text becomes one Text object placed under the source image.

use std::thread;
use std::time::Duration;

use duckx_services::ocr::{ocr_models_cached, run_ocr_blocking};
use gpui_duckx::ProgressBar;

use super::*;

const EXTRACT_GAP: f32 = 16.0;

struct ExtractJob {
    id: ObjectId,
    status: String,
    anim: f32,
    receiver: mpsc::Receiver<Result<String, String>>,
    outcome: Option<Result<String, String>>,
}

#[derive(Default)]
pub(super) struct TextExtractRuntime {
    jobs: Vec<ExtractJob>,
    pump: bool,
}

/// Width and height for a text box that fits `content` at the given metrics.
pub(super) fn text_frame_size(
    content: &str,
    font_size: f32,
    line_height: f32,
    padding: f32,
) -> (f32, f32) {
    let longest = content
        .split('\n')
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(4)
        .max(4);
    let char_w = (font_size * 0.55).max(8.0);
    let width = (longest as f32 * char_w + padding.max(0.0) * 2.0).clamp(80.0, 720.0);
    let lines = if content.is_empty() {
        1
    } else {
        content.split('\n').count().max(1)
    };
    let height = Text::height_for_lines(lines, line_height, padding).max(36.0);
    (width, height)
}

/// Places an axis-aligned text box just below the source image's world bounds.
pub(super) fn extracted_text_transform(
    source: Transform2D,
    source_size: Vec2,
    text_size: Vec2,
    gap: f32,
) -> Transform2D {
    let source_aabb = source.world_aabb(source_size);
    let mut next = Transform2D::IDENTITY;
    let aabb = next.world_aabb(text_size);
    next.translation = Vec2::new(
        source_aabb.min.x - aabb.min.x,
        source_aabb.max.y + gap - aabb.min.y,
    );
    next
}

enum Finish {
    Done,
    Retry(ExtractJob),
}

impl Editor {
    pub(crate) fn cancel_text_extractions(&mut self) {
        self.text_extract.jobs.clear();
    }

    pub(crate) fn text_extract_busy(&self, id: ObjectId) -> bool {
        self.text_extract.jobs.iter().any(|job| job.id == id)
    }

    pub(crate) fn start_text_extraction(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.text_extract_busy(id) {
            self.show_toast(
                SnackbarKind::Warning,
                "Text extraction already in progress for this image",
                cx,
            );
            return;
        }
        let Some(Payload::Image(image)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(image.asset) else {
            self.show_toast(
                SnackbarKind::Error,
                "Text extraction failed: image could not be opened",
                cx,
            );
            return;
        };

        let status = if ocr_models_cached() {
            "Extracting text…".to_string()
        } else {
            "Downloading OCR model…".to_string()
        };
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(run_ocr_blocking(bytes.as_ref()));
        });
        self.text_extract.jobs.push(ExtractJob {
            id,
            status,
            anim: 0.0,
            receiver: rx,
            outcome: None,
        });
        self.ensure_text_extract_pump(window, cx);
        cx.notify();
    }

    fn ensure_text_extract_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text_extract.pump {
            return;
        }
        self.text_extract.pump = true;
        cx.spawn_in(window, async move |this, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let stop = this
                    .update(async_cx, |this, cx| {
                        this.poll_text_extractions(cx);
                        if this.text_extract.jobs.is_empty() {
                            this.text_extract.pump = false;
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

    fn poll_text_extractions(&mut self, cx: &mut Context<Self>) {
        for job in &mut self.text_extract.jobs {
            job.anim = (job.anim + 0.08) % 1.0;
            if job.outcome.is_some() {
                continue;
            }
            job.outcome = match job.receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("text extraction channel closed".to_string()))
                }
            };
        }

        let mut pending = Vec::new();
        let mut rest = Vec::new();
        for job in self.text_extract.jobs.drain(..) {
            if job.outcome.is_some() {
                pending.push(job);
            } else {
                rest.push(job);
            }
        }
        self.text_extract.jobs = rest;
        let mut retry = Vec::new();
        for job in pending {
            match self.finish_text_extraction(job, cx) {
                Finish::Done => {}
                Finish::Retry(job) => retry.push(job),
            }
        }
        self.text_extract.jobs.extend(retry);
        cx.notify();
    }

    fn finish_text_extraction(&mut self, job: ExtractJob, cx: &mut Context<Self>) -> Finish {
        if self.session.active_modal().is_some() {
            return Finish::Retry(job);
        }
        let ExtractJob {
            id,
            status,
            anim,
            receiver,
            outcome,
        } = job;
        let Some(result) = outcome else {
            return Finish::Done;
        };
        let text = match result {
            Ok(text) => text.trim().to_string(),
            Err(err) => {
                self.show_toast(
                    SnackbarKind::Error,
                    format!("Text extraction failed: {err}"),
                    cx,
                );
                return Finish::Done;
            }
        };
        if text.is_empty() {
            self.show_toast(SnackbarKind::Warning, "No text found in image", cx);
            return Finish::Done;
        }

        let document = self.session.document();
        let Some(object) = document.object(id) else {
            return Finish::Done;
        };
        let parent = object.parent();
        let source_transform = object.transform();
        let Some(Payload::Image(image)) = document.object_payload(id) else {
            return Finish::Done;
        };
        let source_size = Vec2::new(image.width, image.height);

        let mut payload = Text::new(&text);
        self.styles.recent.apply_to_text(&mut payload);
        let (width, height) = text_frame_size(
            &text,
            payload.font_size,
            payload.line_height,
            payload.padding,
        );
        payload.width = width;
        payload.height = height;
        payload.ensure_height_for_content();
        let text_size = Vec2::new(payload.width, payload.height);
        let transform =
            extracted_text_transform(source_transform, source_size, text_size, EXTRACT_GAP);

        match self.session.exec(AddObject {
            name: "Extracted Text".to_string(),
            object: NewObject::Text(payload),
            transform,
            parent,
        }) {
            OpResult::Done(_) => {
                self.session.set_mode(EditorMode::Object);
                self.session.set_tool(ToolKind::Select);
                self.show_toast(SnackbarKind::Info, "Text extracted from image", cx);
                Finish::Done
            }
            OpResult::Rejected(OpReject::ModalBusy) => Finish::Retry(ExtractJob {
                id,
                status,
                anim,
                receiver,
                outcome: Some(Ok(text)),
            }),
            OpResult::Rejected(_) => {
                self.show_toast(
                    SnackbarKind::Error,
                    "Text extraction failed: could not create text",
                    cx,
                );
                Finish::Done
            }
        }
    }

    pub(super) fn text_extract_progress_overlay(
        &self,
        theme: &Theme,
        density: Density,
    ) -> Option<AnyElement> {
        if self.text_extract.jobs.is_empty() {
            return None;
        }
        let viewport = self.session.context().viewport();
        let gap = theme.frame.gap(FrameTier::Medium);
        let mut layer = div().absolute().inset_0();
        let mut any = false;
        for job in &self.text_extract.jobs {
            let Some(aabb) = self.session.document().world_aabb(job.id) else {
                continue;
            };
            any = true;
            let min = viewport.world_to_screen(aabb.min);
            let max = viewport.world_to_screen(aabb.max);
            let left = min.x.min(max.x);
            let bottom = min.y.max(max.y);
            let width = (max.x - min.x).abs().max(120.0);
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
                                        Icon::new("text-scan-2")
                                            .size(px(density.sizes().icon_small))
                                            .color(theme.accent)
                                            .theme(theme.clone()),
                                    )
                                    .child(
                                        UiText::new(job.status.clone())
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
    use super::{extracted_text_transform, text_frame_size};
    use duckx_core::{Transform2D, Vec2};

    #[test]
    fn text_lands_below_the_source_image() {
        let source = Transform2D {
            translation: Vec2::new(10.0, 20.0),
            ..Transform2D::IDENTITY
        };
        let placed =
            extracted_text_transform(source, Vec2::new(100.0, 50.0), Vec2::new(80.0, 40.0), 16.0);
        assert_eq!(placed.translation, Vec2::new(10.0, 86.0));
        let text_aabb = placed.world_aabb(Vec2::new(80.0, 40.0));
        let source_aabb = source.world_aabb(Vec2::new(100.0, 50.0));
        assert!(text_aabb.min.y >= source_aabb.max.y + 16.0 - 0.01);
        assert!((text_aabb.min.x - source_aabb.min.x).abs() < 0.01);
    }

    #[test]
    fn text_frame_grows_with_lines_and_clamps_width() {
        let (width, height) = text_frame_size("hi", 24.0, 30.0, 2.0);
        assert!((width - 80.0).abs() < 0.01);
        assert!(height >= 36.0);

        let long = "x".repeat(400);
        let (width, _) = text_frame_size(&long, 24.0, 30.0, 2.0);
        assert!((width - 720.0).abs() < 0.01);

        let lines = "a\nb\nc";
        let (_, short_h) = text_frame_size("a", 24.0, 30.0, 2.0);
        let (_, tall_h) = text_frame_size(lines, 24.0, 30.0, 2.0);
        assert!(tall_h > short_h);
    }
}
