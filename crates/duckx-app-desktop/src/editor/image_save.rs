//! Save a canvas image to a path the user picks.
//!
//! The native save dialog stays on the GPUI side. Decoding, format conversion,
//! and the file write run on a background thread.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::thread;

use image::{DynamicImage, ImageFormat, RgbaImage};

use super::*;

/// Default save-dialog name from the canvas object's name.
pub(super) fn default_save_file_name_with_ext(object_name: &str, default_ext: &str) -> String {
    let name = object_name.trim();
    if name.is_empty() {
        return format!("image.{default_ext}");
    }
    if Path::new(name).extension().is_some() {
        name.to_string()
    } else {
        format!("{name}.{default_ext}")
    }
}

fn format_for_path(path: &Path) -> Result<ImageFormat, String> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("png");
    match ext.to_ascii_lowercase().as_str() {
        "gif" => Ok(ImageFormat::Gif),
        "ico" => Ok(ImageFormat::Ico),
        "ff" => Ok(ImageFormat::Farbfeld),
        _ => Err(format!("Unsupported image format .{ext}")),
    }
}

/// Decodes `bytes` and writes them to `path` in the format implied by the extension.
///
/// Delegates standard & multi-channel formats (`png`, `jpg`, `tif`/`tiff`, `exr`, `webp`, `bmp`)
/// to `duckx_render::image_export`. The parent folder must already exist. An existing file at
/// `path` is replaced.
pub(super) fn save_image_bytes(bytes: &[u8], path: &Path) -> Result<(), String> {
    if duckx_core::is_animated_image_bytes(bytes)
        && let Some(src_ext) = duckx_core::detect_image_asset_extension(bytes)
        && let Some(dst_ext) = path.extension().and_then(|e| e.to_str())
        && (dst_ext.eq_ignore_ascii_case(src_ext)
            || (src_ext == "png" && dst_ext.eq_ignore_ascii_case("apng")))
    {
        return write_raw_animation_file(bytes, path);
    }
    if let Some(output_fmt) = duckx_core::OutputImageFormat::from_path(path) {
        let decoded = duckx_render::decode_image_bytes(bytes)
            .map_err(|_| "Image could not be opened".to_string())?;
        return duckx_render::save_image_to_path(
            &decoded,
            path,
            output_fmt,
            &duckx_render::ImageEncodeOptions::default(),
        );
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err(format!(
            "Output folder does not exist: {}",
            parent.display()
        ));
    }
    let format = format_for_path(path)?;
    let decoded = duckx_render::decode_image_bytes(bytes)
        .map_err(|_| "Image could not be opened".to_string())?;
    let rgba = RgbaImage::from_raw(decoded.width, decoded.height, decoded.rgba.to_vec())
        .ok_or_else(|| "Image buffer invalid".to_string())?;
    let mut encoded = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba)
        .write_to(&mut encoded, format)
        .map_err(|err| format!("Encode failed: {err}"))?;
    write_replacing(path, &encoded.into_inner())
}

fn write_raw_animation_file(bytes: &[u8], path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err(format!(
            "Output folder does not exist: {}",
            parent.display()
        ));
    }
    write_replacing(path, bytes)
}

pub(super) fn write_replacing(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("png");
    let tmp = parent.join(format!(
        ".duckx_save_{}_{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0),
        ext
    ));
    let result = (|| -> Result<(), String> {
        std::fs::write(&tmp, bytes).map_err(|err| format!("Write failed: {err}"))?;
        if path.exists() {
            std::fs::remove_file(path).map_err(|err| format!("Replace failed: {err}"))?;
        }
        std::fs::rename(&tmp, path).map_err(|err| format!("Rename failed: {err}"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

struct PendingImageSave {
    path: PathBuf,
    receiver: mpsc::Receiver<Result<(), String>>,
}

#[derive(Default)]
pub(super) struct ImageSaveRuntime {
    jobs: Vec<PendingImageSave>,
    pump: bool,
}

impl Editor {
    /// Opens a save dialog and exports `id` to the chosen path.
    pub(crate) fn save_image_object(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::Image(image)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(image.asset) else {
            self.show_toast(SnackbarKind::Error, "Image data missing", cx);
            return;
        };
        let has_extra = self
            .images
            .decoded(image.asset)
            .is_some_and(|d| !d.extra_channels.is_empty());
        let default_ext = if duckx_render::is_exr_bytes(&bytes) {
            "exr"
        } else if has_extra || duckx_render::is_tiff_bytes(&bytes) {
            "tif"
        } else if duckx_core::is_tga_bytes(&bytes) {
            "tga"
        } else if bytes.starts_with(b"qoif") {
            "qoi"
        } else if bytes.starts_with(b"#?RADIANCE") || bytes.starts_with(b"#?RGBE") {
            "hdr"
        } else {
            "png"
        };
        let suggested = default_save_file_name_with_ext(
            self.session
                .document()
                .object(id)
                .map(|object| object.name())
                .unwrap_or(""),
            default_ext,
        );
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
            let mut chosen = match picker_outcome(rx.await) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            if chosen.extension().is_none() {
                chosen.set_extension(default_ext);
            }
            let _ = this.update(cx, |this, cx| {
                this.start_image_save(bytes, chosen, cx);
            });
        })
        .detach();
    }

    /// Opens a save dialog and writes the original raw animated image bytes without flattening.
    pub(crate) fn save_animated_image_object(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::AnimatedImage(anim)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(anim.asset) else {
            self.show_toast(SnackbarKind::Error, "Animation data missing", cx);
            return;
        };
        let default_ext = duckx_core::detect_image_asset_extension(&bytes).unwrap_or("gif");
        let suggested = default_save_file_name_with_ext(
            self.session
                .document()
                .object(id)
                .map(|object| object.name())
                .unwrap_or(""),
            default_ext,
        );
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
            let mut chosen = match picker_outcome(rx.await) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            if chosen.extension().is_none() {
                chosen.set_extension(default_ext);
            }
            let _ = this.update(cx, |this, cx| {
                this.start_raw_animation_save(bytes, chosen, cx);
            });
        })
        .detach();
    }

    fn start_raw_animation_save(&mut self, bytes: Arc<[u8]>, path: PathBuf, cx: &mut Context<Self>) {
        let (tx, rx) = mpsc::channel();
        let write_path = path.clone();
        thread::spawn(move || {
            let _ = tx.send(write_raw_animation_file(bytes.as_ref(), &write_path));
        });
        self.image_saves
            .jobs
            .push(PendingImageSave { path, receiver: rx });
        self.ensure_image_save_pump(cx);
    }

    fn start_image_save(&mut self, bytes: Arc<[u8]>, path: PathBuf, cx: &mut Context<Self>) {
        let (tx, rx) = mpsc::channel();
        let write_path = path.clone();
        thread::spawn(move || {
            let _ = tx.send(save_image_bytes(bytes.as_ref(), &write_path));
        });
        self.image_saves
            .jobs
            .push(PendingImageSave { path, receiver: rx });
        self.ensure_image_save_pump(cx);
    }

    fn ensure_image_save_pump(&mut self, cx: &mut Context<Self>) {
        if self.image_saves.pump {
            return;
        }
        self.image_saves.pump = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let stop = this
                    .update(cx, |this, cx| {
                        this.poll_image_saves(cx);
                        if this.image_saves.jobs.is_empty() {
                            this.image_saves.pump = false;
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

    fn poll_image_saves(&mut self, cx: &mut Context<Self>) {
        let mut index = 0;
        while index < self.image_saves.jobs.len() {
            let job = &self.image_saves.jobs[index];
            match job.receiver.try_recv() {
                Ok(Ok(())) => {
                    let path = self.image_saves.jobs[index].path.clone();
                    self.image_saves.jobs.remove(index);
                    self.show_toast(
                        SnackbarKind::Info,
                        format!("Saved to {}", path.display()),
                        cx,
                    );
                }
                Ok(Err(err)) => {
                    self.image_saves.jobs.remove(index);
                    self.show_toast(SnackbarKind::Error, err, cx);
                }
                Err(TryRecvError::Empty) => index += 1,
                Err(TryRecvError::Disconnected) => {
                    self.image_saves.jobs.remove(index);
                    self.show_toast(SnackbarKind::Error, "Save failed", cx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{default_save_file_name_with_ext, save_image_bytes};
    use image::{DynamicImage, ImageFormat, RgbaImage};
    use std::io::Cursor;

    fn solid_png() -> Vec<u8> {
        let image = RgbaImage::from_pixel(2, 1, image::Rgba([10, 20, 30, 255]));
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn default_save_name_keeps_an_extension_and_fills_default() {
        assert_eq!(default_save_file_name_with_ext("", "png"), "image.png");
        assert_eq!(default_save_file_name_with_ext("   ", "png"), "image.png");
        assert_eq!(default_save_file_name_with_ext("photo", "png"), "photo.png");
        assert_eq!(default_save_file_name_with_ext("photo", "tif"), "photo.tif");
        assert_eq!(
            default_save_file_name_with_ext("photo.jpg", "tif"),
            "photo.jpg"
        );
    }

    #[test]
    fn save_image_bytes_writes_png_and_jpeg_and_refuses_a_missing_folder() {
        let dir = std::env::temp_dir().join(format!(
            "duckx_image_save_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = solid_png();

        let png = dir.join("out.png");
        save_image_bytes(&source, &png).unwrap();
        let loaded = image::open(&png).unwrap().to_rgba8();
        assert_eq!(loaded.dimensions(), (2, 1));
        assert_eq!(loaded.get_pixel(0, 0).0, [10, 20, 30, 255]);

        std::fs::write(&png, b"stale").unwrap();
        save_image_bytes(&source, &png).unwrap();
        assert_eq!(image::open(&png).unwrap().width(), 2);

        let jpeg = dir.join("out.jpg");
        save_image_bytes(&source, &jpeg).unwrap();
        let jpeg_image = image::open(&jpeg).unwrap();
        assert_eq!((jpeg_image.width(), jpeg_image.height()), (2, 1));

        let missing = dir.join("missing-dir").join("out.png");
        assert!(save_image_bytes(&source, &missing).is_err());
        assert!(!missing.exists());

        let tiff = dir.join("out.tiff");
        save_image_bytes(&source, &tiff).unwrap();
        let decoded_tiff =
            duckx_render::decode_image_bytes(&std::fs::read(&tiff).unwrap()).unwrap();
        assert_eq!((decoded_tiff.width, decoded_tiff.height), (2, 1));
        assert_eq!(&decoded_tiff.rgba[0..4], &[10, 20, 30, 255]);

        let exr = dir.join("out.exr");
        save_image_bytes(&source, &exr).unwrap();
        let decoded_exr = duckx_render::decode_image_bytes(&std::fs::read(&exr).unwrap()).unwrap();
        assert_eq!((decoded_exr.width, decoded_exr.height), (2, 1));

        let bad_ext = dir.join("out.xyz");
        assert!(save_image_bytes(&source, &bad_ext).is_err());
        assert!(!bad_ext.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
