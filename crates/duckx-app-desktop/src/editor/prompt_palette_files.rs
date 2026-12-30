//! Returned-file & generated-image placement, Save As, Focus, and Floating Island UI
//! for Prompt Palette (`Ctrl+Shift+P`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use duckx_core::Command;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, Window, div, px,
};
use gpui_duckx::{
    Button, ButtonVariant, Density, Elevation, Frame, Icon, SnackbarKind, SurfaceKind,
    Text as UiText, Theme, to_hsla,
};
use serde_json::json;

use super::Editor;
use crate::ai::{AiReturnedFile, encode_base64};
use crate::picker::{PickerOutcome, picker_outcome};

const MAX_AUTO_IMAGE_EDGE: f32 = 640.0;
const MAX_AUTO_SVG_EDGE: f32 = 360.0;
const DEFAULT_SVG_SIZE: f32 = 240.0;
const PLACEMENT_GAP: f32 = 24.0;

#[derive(Clone, Debug)]
pub(crate) struct PromptReturnedFile {
    pub(crate) id: u64,
    pub(crate) filename: String,
    pub(crate) mime_type: String,
    pub(crate) bytes: Arc<[u8]>,
    pub(crate) canvas_key: Option<String>,
}

fn fit_edge(w: f32, h: f32, max_edge: f32) -> (f32, f32) {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let longest = w.max(h);
    if longest <= max_edge {
        return (w, h);
    }
    let scale = max_edge / longest;
    ((w * scale).max(1.0), (h * scale).max(1.0))
}

fn format_byte_size(len: usize) -> String {
    if len < 1024 {
        format!("{len} B")
    } else if len < 1024 * 1024 {
        format!("{:.1} KB", len as f64 / 1024.0)
    } else {
        format!("{:.1} MB", len as f64 / (1024.0 * 1024.0))
    }
}

fn file_icon_name(filename: &str, mime_type: &str) -> &'static str {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = mime_type.trim().to_ascii_lowercase();
    if mime == "image/svg+xml" || ext == "svg" {
        "vector"
    } else if mime.starts_with("image/")
        || matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff"
        )
    {
        "photo"
    } else if mime == "text/markdown" || matches!(ext.as_str(), "md" | "markdown") {
        "markdown"
    } else if mime == "application/pdf" || ext == "pdf" {
        "file-type-pdf"
    } else if mime.starts_with("audio/")
        || matches!(ext.as_str(), "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac")
    {
        "music"
    } else if mime.starts_with("video/") || matches!(ext.as_str(), "mp4" | "webm" | "mov" | "mkv") {
        "movie"
    } else if mime == "application/zip"
        || matches!(ext.as_str(), "zip" | "tar" | "gz" | "7z" | "rar")
    {
        "file-zip"
    } else if duckx_core::code_language_from_filename(filename).is_some()
        || matches!(
            mime.as_str(),
            "application/json"
                | "text/html"
                | "text/css"
                | "text/csv"
                | "text/xml"
                | "application/xml"
                | "application/javascript"
                | "text/javascript"
        )
    {
        "file-code"
    } else {
        "file"
    }
}

fn is_markdown_file(filename: &str, mime_type: &str) -> bool {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = mime_type.trim().to_ascii_lowercase();
    mime == "text/markdown" || matches!(ext.as_str(), "md" | "markdown")
}

fn is_code_file(filename: &str, mime_type: &str) -> Option<String> {
    if let Some(lang) = duckx_core::code_language_from_filename(filename) {
        return Some(lang.to_string());
    }
    let mime = mime_type.trim().to_ascii_lowercase();
    match mime.as_str() {
        "application/json" => Some("json".to_string()),
        "text/html" => Some("html".to_string()),
        "text/css" => Some("css".to_string()),
        "text/csv" => Some("csv".to_string()),
        "text/xml" | "application/xml" => Some("xml".to_string()),
        "application/javascript" | "text/javascript" => Some("javascript".to_string()),
        _ => None,
    }
}

fn is_plain_text_file(filename: &str, mime_type: &str) -> bool {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = mime_type.trim().to_ascii_lowercase();
    mime == "text/plain" || ext == "txt"
}

fn image_pixel_dimensions(bytes: &[u8]) -> Option<(f32, f32)> {
    if let Ok(decoded) = duckx_render::decode_image_bytes(bytes) {
        return Some((decoded.width as f32, decoded.height as f32));
    }
    None
}

impl Editor {
    /// Places any canvas-compatible returned files onto the live canvas and records
    /// ALL returned files (including non-canvas binaries) in Prompt Palette's output list.
    pub(super) fn place_returned_files(
        &mut self,
        files: Vec<AiReturnedFile>,
        placement: Option<(f32, f32, Option<f32>, Option<f32>)>,
        source_label: &str,
        cx: &mut Context<Self>,
    ) -> Result<Vec<PromptReturnedFile>, String> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let vp_center = self.session.context().viewport().pan();
        let (base_x, base_y, req_w, req_h) = placement
            .unwrap_or((vp_center.x, vp_center.y, None, None));
        let mut cursor_x = base_x;
        let mut records = Vec::with_capacity(files.len());
        let multiple = files.len() > 1;

        for (idx, file) in files.into_iter().enumerate() {
            if file.bytes.is_empty() {
                continue;
            }
            let filename = file.display_name(idx);
            let mime_type = file.mime_type.clone();
            let raw_bytes = file.bytes;
            let mut canvas_key: Option<String> = None;

            let mut placed_w = 0.0f32;
            let cmd_val = if file_is_svg(&filename, &mime_type, &raw_bytes) {
                let (iw, ih) = duckx_render::svg_intrinsic_size(&raw_bytes)
                    .unwrap_or((DEFAULT_SVG_SIZE, DEFAULT_SVG_SIZE));
                let (w, h) = match (req_w, req_h) {
                    (Some(w), Some(h)) => (w.max(16.0), h.max(16.0)),
                    _ => fit_edge(iw.max(48.0), ih.max(48.0), MAX_AUTO_SVG_EDGE),
                };
                placed_w = w;
                let x = if multiple { cursor_x } else { base_x - w * 0.5 };
                let y = base_y - h * 0.5;
                Some(json!([{
                    "cmd": "add_svg",
                    "name": filename,
                    "bytes_base64": encode_base64(&raw_bytes),
                    "x": x,
                    "y": y,
                    "width": w,
                    "height": h
                }]))
            } else if file_is_raster_image(&mime_type, &raw_bytes) {
                let (iw, ih) = image_pixel_dimensions(&raw_bytes).unwrap_or((512.0, 512.0));
                let (w, h) = match (req_w, req_h) {
                    (Some(w), Some(h)) => (w.max(16.0), h.max(16.0)),
                    (Some(w), None) => {
                        let scale = w.max(16.0) / iw.max(1.0);
                        (w.max(16.0), (ih * scale).max(16.0))
                    }
                    (None, Some(h)) => {
                        let scale = h.max(16.0) / ih.max(1.0);
                        ((iw * scale).max(16.0), h.max(16.0))
                    }
                    (None, None) => fit_edge(iw, ih, MAX_AUTO_IMAGE_EDGE),
                };
                placed_w = w;
                let x = if multiple { cursor_x } else { base_x - w * 0.5 };
                let y = base_y - h * 0.5;
                let cmd_name = if duckx_core::is_animated_image_bytes(&raw_bytes) {
                    "add_animated_image"
                } else {
                    "add_image"
                };
                Some(json!([{
                    "cmd": cmd_name,
                    "name": filename,
                    "bytes_base64": encode_base64(&raw_bytes),
                    "x": x,
                    "y": y,
                    "width": w,
                    "height": h
                }]))
            } else if let Ok(text) = std::str::from_utf8(&raw_bytes)
                && !text.trim().is_empty()
            {
                if is_markdown_file(&filename, &mime_type) {
                    let w = req_w.unwrap_or(380.0);
                    let h = req_h.unwrap_or(280.0);
                    placed_w = w;
                    let x = if multiple { cursor_x } else { base_x - w * 0.5 };
                    let y = base_y - h * 0.5;
                    Some(json!([{
                        "cmd": "add_object",
                        "name": filename,
                        "kind": "markdown",
                        "x": x,
                        "y": y,
                        "data": { "markdown": text, "filename": filename, "width": w, "height": h }
                    }]))
                } else if let Some(lang) = is_code_file(&filename, &mime_type) {
                    let w = req_w.unwrap_or(420.0);
                    let h = req_h.unwrap_or(280.0);
                    placed_w = w;
                    let x = if multiple { cursor_x } else { base_x - w * 0.5 };
                    let y = base_y - h * 0.5;
                    Some(json!([{
                        "cmd": "add_object",
                        "name": filename,
                        "kind": "code_block",
                        "x": x,
                        "y": y,
                        "data": { "language": lang, "filename": filename, "code": text, "width": w, "height": h }
                    }]))
                } else if is_plain_text_file(&filename, &mime_type) {
                    let w = req_w.unwrap_or(360.0);
                    placed_w = w;
                    let x = if multiple { cursor_x } else { base_x - w * 0.5 };
                    let y = base_y - 60.0;
                    if text.chars().count() > 400 || text.contains("\n\n") {
                        Some(json!([{
                            "cmd": "add_object",
                            "name": filename,
                            "kind": "markdown",
                            "x": x,
                            "y": base_y - 140.0,
                            "data": { "markdown": text, "filename": filename, "width": w, "height": 280.0 }
                        }]))
                    } else {
                        Some(json!([{
                            "cmd": "add_text",
                            "name": filename,
                            "text": text,
                            "x": x,
                            "y": y,
                            "width": w
                        }]))
                    }
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(val) = cmd_val {
                let cmds: Vec<Command> = serde_json::from_value(val)
                    .map_err(|e| format!("Failed to build canvas command for {filename}: {e}"))?;
                match self.exec_live_commands(
                    cmds,
                    true,
                    Some(filename.clone()),
                    Some(source_label.to_string()),
                    None,
                    false,
                    false,
                    cx,
                ) {
                    Ok(res) => {
                        canvas_key = res
                            .pointer("/results/0/key")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string);
                        if multiple {
                            cursor_x += placed_w + PLACEMENT_GAP;
                        }
                    }
                    Err((_code, err)) => {
                        log::warn!("Prompt Palette failed to place {filename}: {err}");
                    }
                }
            }

            let id = self.prompt_palette.alloc_returned_file_id();
            let rec = PromptReturnedFile {
                id,
                filename,
                mime_type,
                bytes: Arc::from(raw_bytes),
                canvas_key,
            };
            self.prompt_palette.push_returned_file(rec.clone());
            records.push(rec);
        }

        cx.notify();
        Ok(records)
    }

    pub(super) fn save_prompt_returned_file(
        &mut self,
        file_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rec) = self
            .prompt_palette
            .returned_files()
            .iter()
            .find(|r| r.id == file_id)
            .cloned()
        else {
            return;
        };
        let suggested = rec.filename.clone();
        let bytes = rec.bytes.clone();
        let start_dir = self
            .doc_io
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));

        cx.spawn_in(window, async move |this, cx| {
            let Ok(rx) = cx.update(|_, cx| cx.prompt_for_new_path(&start_dir, Some(&suggested)))
            else {
                return;
            };
            let chosen = match picker_outcome(rx.await) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            let write_path = chosen.clone();
            let write_res = cx
                .background_executor()
                .spawn(async move { std::fs::write(&write_path, bytes.as_ref()) })
                .await;
            let _ = this.update(cx, |this, cx| match write_res {
                Ok(()) => {
                    let label = chosen
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&suggested);
                    this.show_toast(SnackbarKind::Success, format!("Saved {label}"), cx);
                }
                Err(err) => {
                    this.show_toast(
                        SnackbarKind::Error,
                        format!("Failed to save file: {err}"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub(super) fn focus_prompt_returned_file(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(id) = self.session.document().object_by_key(key) else {
            self.show_toast(
                SnackbarKind::Warning,
                "Object is no longer on the canvas",
                cx,
            );
            return;
        };
        let Some(bounds) = self.session.document().world_aabb(id) else {
            return;
        };
        self.session.select_set(vec![id]);
        let center = duckx_core::Vec2::new(
            (bounds.min.x + bounds.max.x) * 0.5,
            (bounds.min.y + bounds.max.y) * 0.5,
        );
        self.animate_camera_to(Some(center), None, cx);
        cx.notify();
    }

    pub(super) fn prompt_palette_returned_files_island(
        &self,
        theme: &Theme,
        density: Density,
        palette_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.prompt_palette.is_running() {
            return None;
        }
        let files = self.prompt_palette.returned_files();
        if files.is_empty() {
            return None;
        }
        let view_dismiss = cx.entity();
        let header_title = if files.len() == 1 {
            "AI Output (1)".to_string()
        } else {
            format!("AI Output ({})", files.len())
        };
        let caption = self.prompt_palette.returned_caption();

        let mut island = Frame::medium()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .width(px(palette_w))
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(6.0))
                    .pb(px(2.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .overflow_hidden()
                            .child(
                                Icon::new("sparkles")
                                    .size(px(14.0))
                                    .color(theme.accent)
                                    .theme(theme.clone()),
                            )
                            .child(
                                UiText::new(header_title)
                                    .sm()
                                    .medium()
                                    .color(theme.text.primary)
                                    .theme(theme.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(if let Some(cap) = caption {
                                        UiText::new(cap.to_string())
                                            .xs()
                                            .color(theme.text.muted)
                                            .theme(theme.clone())
                                    } else {
                                        UiText::new("")
                                            .xs()
                                            .theme(theme.clone())
                                    }),
                            ),
                    )
                    .child(
                        Button::icon_square("x")
                            .id("prompt-palette-files-dismiss")
                            .small()
                            .ghost()
                            .tooltip("Dismiss outputs")
                            .on_click(move |_, cx| {
                                view_dismiss.update(cx, |this, cx| {
                                    this.prompt_palette.clear_returned_files();
                                    cx.notify();
                                });
                            })
                            .theme(theme.clone())
                            .density(density),
                    ),
            );

        for rec in files.iter().take(6) {
            let icon = file_icon_name(&rec.filename, &rec.mime_type);
            let meta_label = if rec.canvas_key.is_some() {
                format!("{} · On canvas", format_byte_size(rec.bytes.len()))
            } else {
                let ext = Path::new(&rec.filename)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("file")
                    .to_ascii_uppercase();
                format!("{} · {ext}", format_byte_size(rec.bytes.len()))
            };
            let view_save = cx.entity();
            let save_id = rec.id;
            let mut row = div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(6.0))
                .py(px(3.0))
                .rounded(px(theme.frame.small.radius))
                .bg(to_hsla(theme.field.bg))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .overflow_hidden()
                        .child(
                            Icon::new(icon)
                                .size(px(14.0))
                                .color(theme.text.secondary)
                                .theme(theme.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(
                                    UiText::new(rec.filename.clone())
                                        .sm()
                                        .color(theme.text.primary)
                                        .theme(theme.clone()),
                                ),
                        )
                        .child(
                            UiText::new(meta_label)
                                .xs()
                                .color(theme.text.muted)
                                .theme(theme.clone()),
                        ),
                );

            let mut actions = div().flex().flex_row().items_center().gap(px(4.0));
            if let Some(ref key) = rec.canvas_key {
                let view_focus = cx.entity();
                let focus_key = key.clone();
                actions = actions.child(
                    Button::icon_square("focus-2")
                        .id(gpui::SharedString::from(format!("prompt-file-focus-{}", rec.id)))
                        .small()
                        .variant(ButtonVariant::Ghost)
                        .tooltip("Focus on canvas")
                        .on_click(move |_, cx| {
                            let target = focus_key.clone();
                            view_focus.update(cx, |this, cx| {
                                this.focus_prompt_returned_file(&target, cx);
                            });
                        })
                        .theme(theme.clone())
                        .density(density),
                );
            }
            actions = actions.child(
                Button::icon_square("download")
                    .id(gpui::SharedString::from(format!("prompt-file-save-{}", rec.id)))
                    .small()
                    .variant(ButtonVariant::Secondary)
                    .tooltip("Save As…")
                    .on_click(move |window, cx| {
                        view_save.update(cx, |this, cx| {
                            this.save_prompt_returned_file(save_id, window, cx);
                        });
                    })
                    .theme(theme.clone())
                    .density(density),
            );
            row = row.child(actions);
            island = island.child(row);
        }

        Some(island.into_any_element())
    }
}

fn file_is_svg(filename: &str, mime_type: &str, bytes: &[u8]) -> bool {
    let mime = mime_type.trim().to_ascii_lowercase();
    if mime == "image/svg+xml" || filename.to_ascii_lowercase().ends_with(".svg") {
        return true;
    }
    if (mime.starts_with("text/") || mime == "application/xml" || mime.is_empty())
        && let Ok(s) = std::str::from_utf8(bytes)
    {
        let t = s.trim_start();
        return t.starts_with("<svg") || (t.starts_with("<?xml") && t.contains("<svg"));
    }
    false
}

fn file_is_raster_image(mime_type: &str, bytes: &[u8]) -> bool {
    let mime = mime_type.trim().to_ascii_lowercase();
    if mime.starts_with("image/") && mime != "image/svg+xml" {
        return true;
    }
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
}
