//! Modular per-format image encoding and atomic file saving.
//!
//! Each supported [`OutputImageFormat`] lives in its own module implementing
//! [`FormatEncoder`]. Adding a new export format in the future requires adding
//! a variant to `duckx_core::OutputImageFormat`, creating a new submodule here,
//! and registering it in [`encoder_for`].

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use duckx_core::OutputImageFormat;
use image::{RgbImage, RgbaImage};

use crate::decode::DecodedImage;

pub mod bmp;
pub mod exr;
pub mod hdr;
pub mod jpeg;
pub mod png;
pub mod pnm;
pub mod qoi;
pub mod tga;
pub mod tiff;
pub mod webp;

pub use bmp::encode_bmp;
pub use exr::encode_exr;
pub use hdr::encode_hdr;
pub use jpeg::encode_jpeg;
pub use png::encode_png;
pub use pnm::encode_pnm;
pub use qoi::encode_qoi;
pub use tga::encode_tga;
pub use tiff::encode_tiff;
pub use webp::encode_webp;

static SAVE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Per-encode options shared across all [`FormatEncoder`] implementations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageEncodeOptions {
    /// JPEG compression quality (`1..=100`, default `92`).
    pub jpeg_quality: u8,
}

impl Default for ImageEncodeOptions {
    fn default() -> Self {
        Self { jpeg_quality: 92 }
    }
}

/// Format-specific encoder for [`DecodedImage`] buffers.
pub trait FormatEncoder: Send + Sync {
    fn format(&self) -> OutputImageFormat;
    fn encode(&self, image: &DecodedImage, options: &ImageEncodeOptions) -> Result<Vec<u8>, String>;
}

/// Returns the static [`FormatEncoder`] implementation for `format`.
pub fn encoder_for(format: OutputImageFormat) -> &'static dyn FormatEncoder {
    match format {
        OutputImageFormat::Png => &png::PngFormatEncoder,
        OutputImageFormat::Jpeg => &jpeg::JpegFormatEncoder,
        OutputImageFormat::Tiff => &tiff::TiffFormatEncoder,
        OutputImageFormat::Exr => &exr::ExrFormatEncoder,
        OutputImageFormat::WebP => &webp::WebpFormatEncoder,
        OutputImageFormat::Bmp => &bmp::BmpFormatEncoder,
        OutputImageFormat::Tga => &tga::TgaFormatEncoder,
        OutputImageFormat::Qoi => &qoi::QoiFormatEncoder,
        OutputImageFormat::Hdr => &hdr::HdrFormatEncoder,
        OutputImageFormat::Pnm => &pnm::PnmFormatEncoder,
    }
}

/// Encodes `image` into the requested [`OutputImageFormat`].
pub fn encode_image(
    image: &DecodedImage,
    format: OutputImageFormat,
    options: &ImageEncodeOptions,
) -> Result<Vec<u8>, String> {
    encoder_for(format).encode(image, options)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileCompare {
    Equal,
    Different,
    Cancelled,
}

fn file_bytes_equal(path: &Path, expected: &[u8], cancel: &AtomicBool) -> FileCompare {
    let Ok(meta) = std::fs::metadata(path) else {
        return FileCompare::Different;
    };
    if !meta.is_file() || meta.len() != expected.len() as u64 {
        return FileCompare::Different;
    }
    let Ok(mut file) = File::open(path) else {
        return FileCompare::Different;
    };
    let mut buf = [0u8; 65536];
    let mut offset = 0usize;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return FileCompare::Cancelled;
        }
        let Ok(read_len) = file.read(&mut buf) else {
            return FileCompare::Different;
        };
        if read_len == 0 {
            return if offset == expected.len() {
                FileCompare::Equal
            } else {
                FileCompare::Different
            };
        }
        let Some(end) = offset.checked_add(read_len) else {
            return FileCompare::Different;
        };
        if end > expected.len() || expected[offset..end] != buf[..read_len] {
            return FileCompare::Different;
        }
        offset = end;
    }
}

/// Writes `image` atomically to `path` using `format` ONLY if its parent folder already exists.
///
/// Never creates missing directories. Skips rewriting if `path` already has identical bytes.
/// Returns `Ok(false)` when `cancel` is triggered before or during encoding/comparison.
pub fn save_image_atomic_no_mkdir(
    image: &DecodedImage,
    path: &Path,
    format: OutputImageFormat,
    options: &ImageEncodeOptions,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err(format!(
            "Output folder does not exist: {}",
            parent.display()
        ));
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok(false);
    }

    let bytes = encode_image(image, format, options)?;

    if cancel.load(Ordering::Relaxed) {
        return Ok(false);
    }

    match file_bytes_equal(path, &bytes, cancel) {
        FileCompare::Equal => return Ok(true),
        FileCompare::Cancelled => return Ok(false),
        FileCompare::Different => {}
    }

    let pid = std::process::id();
    let seq = SAVE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_else(|| format.extension());
    let tmp_path = parent.join(format!(".duckx_save_tmp_{pid}_{seq}.{ext}"));

    let write_res = (|| -> Result<(), String> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("Create temp file failed: {e}"))?;
        let mut writer = BufWriter::new(file);
        writer
            .write_all(&bytes)
            .map_err(|e| format!("Write failed: {e}"))?;
        writer.flush().map_err(|e| format!("Flush failed: {e}"))?;
        let file: File = writer
            .into_inner()
            .map_err(|e| format!("Flush failed: {}", e.into_error()))?;
        file.sync_all().map_err(|e| format!("Sync failed: {e}"))?;
        drop(file);
        std::fs::rename(&tmp_path, path).map_err(|e| format!("Rename failed: {e}"))?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    write_res?;
    Ok(true)
}

/// Convenience wrapper over [`save_image_atomic_no_mkdir`] for non-cancellable saves.
pub fn save_image_to_path(
    image: &DecodedImage,
    path: &Path,
    format: OutputImageFormat,
    options: &ImageEncodeOptions,
) -> Result<(), String> {
    let cancel = AtomicBool::new(false);
    let _ = save_image_atomic_no_mkdir(image, path, format, options, &cancel)?;
    Ok(())
}

pub(crate) fn validate_image_buffers(image: &DecodedImage) -> Result<(u32, u32, usize), String> {
    if image.width == 0 || image.height == 0 {
        return Err("Invalid zero image dimensions".to_string());
    }
    let pixels = (image.width as usize)
        .checked_mul(image.height as usize)
        .ok_or_else(|| "Image dimensions overflow".to_string())?;
    let expected_rgba = pixels
        .checked_mul(4)
        .ok_or_else(|| "Image buffer size overflow".to_string())?;
    if image.rgba.len() != expected_rgba {
        return Err("Invalid RGBA buffer length".to_string());
    }
    for ch in &image.extra_channels {
        if ch.data.len() != pixels {
            return Err(format!("Invalid extra channel '{}' buffer length", ch.name));
        }
    }
    Ok((image.width, image.height, pixels))
}

pub(crate) fn rgba_image_from_decoded(image: &DecodedImage) -> Result<RgbaImage, String> {
    let _ = validate_image_buffers(image)?;
    RgbaImage::from_raw(image.width, image.height, image.rgba.to_vec())
        .ok_or_else(|| "Invalid output image buffer".to_string())
}

/// Composites straight RGBA8 pixels over opaque white `[255, 255, 255]` so
/// transparent regions do not turn black when encoded as JPEG.
pub(crate) fn composite_rgba_over_white(
    width: u32,
    height: u32,
    straight_rgba: &[u8],
) -> Result<RgbImage, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Image dimensions overflow".to_string())?;
    if straight_rgba.len() != expected {
        return Err("Invalid RGBA buffer length".to_string());
    }
    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for px in straight_rgba.as_chunks::<4>().0 {
        let a = px[3] as u16;
        let inv = 255 - a;
        let r = ((px[0] as u16 * a + 255 * inv + 127) / 255) as u8;
        let g = ((px[1] as u16 * a + 255 * inv + 127) / 255) as u8;
        let b = ((px[2] as u16 * a + 255 * inv + 127) / 255) as u8;
        rgb.push(r);
        rgb.push(g);
        rgb.push(b);
    }
    RgbImage::from_raw(width, height, rgb).ok_or_else(|| "Invalid RGB buffer".to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use duckx_core::OutputImageFormat;

    use super::{ImageEncodeOptions, encode_image, save_image_atomic_no_mkdir, save_image_to_path};
    use crate::decode::{DecodedImage, ExtraChannel};
    use crate::multichannel::decode_image_bytes;

    fn sample_multichannel() -> DecodedImage {
        DecodedImage {
            width: 2,
            height: 2,
            rgba: Arc::from([
                200, 100, 40, 255, //
                0, 0, 0, 0, // transparent pixel -> composites to white in JPEG
                50, 150, 220, 255, //
                120, 60, 180, 128,
            ]),
            extra_channels: vec![
                ExtraChannel {
                    name: "Alpha 1".to_string(),
                    data: Arc::from([10, 20, 30, 40]),
                },
                ExtraChannel {
                    name: "Roughness".to_string(),
                    data: Arc::from([250, 200, 150, 100]),
                },
            ],
        }
    }

    #[test]
    fn encodes_all_output_formats_with_expected_channel_semantics() {
        let img = sample_multichannel();
        let opts = ImageEncodeOptions::default();

        for fmt in OutputImageFormat::ALL {
            let bytes = encode_image(&img, fmt, &opts).expect("encode format");
            let decoded = decode_image_bytes(&bytes).expect("decode roundtrip");
            assert_eq!((decoded.width, decoded.height), (2, 2));

            if fmt.supports_custom_channels() {
                assert_eq!(decoded.extra_channels.len(), 2, "format {fmt:?}");
                assert_eq!(decoded.extra_channels[0].name, "Alpha 1");
                assert_eq!(decoded.extra_channels[1].name, "Roughness");
            } else {
                assert!(decoded.extra_channels.is_empty(), "format {fmt:?}");
            }

            if !fmt.supports_alpha() {
                // Transparent pixel (index 1) was composited over white, not black.
                let px1 = &decoded.rgba[4..8];
                assert!(
                    px1[0] > 235 && px1[1] > 235 && px1[2] > 235,
                    "format {fmt:?} transparent px1={px1:?}"
                );
                assert_eq!(px1[3], 255, "format {fmt:?}");
            }
        }
    }

    #[test]
    fn save_image_atomic_overwrites_refuses_missing_dir_and_respects_cancel() {
        let dir = std::env::temp_dir().join(format!(
            "duckx_image_export_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let img = sample_multichannel();
        let opts = ImageEncodeOptions::default();

        // Save TIFF with custom channels, then switch to JPEG on same stem.
        let tif_path = dir.join("render.tif");
        save_image_to_path(&img, &tif_path, OutputImageFormat::Tiff, &opts).unwrap();
        let tif_dec = decode_image_bytes(&std::fs::read(&tif_path).unwrap()).unwrap();
        assert_eq!(tif_dec.extra_channels.len(), 2);

        let jpg_path = dir.join("render.jpg");
        save_image_to_path(&img, &jpg_path, OutputImageFormat::Jpeg, &opts).unwrap();
        let jpg_dec = decode_image_bytes(&std::fs::read(&jpg_path).unwrap()).unwrap();
        assert_eq!((jpg_dec.width, jpg_dec.height), (2, 2));
        assert!(jpg_dec.extra_channels.is_empty());

        // Overwrite existing file cleanly.
        std::fs::write(&jpg_path, b"stale").unwrap();
        save_image_to_path(&img, &jpg_path, OutputImageFormat::Jpeg, &opts).unwrap();
        assert_eq!(
            decode_image_bytes(&std::fs::read(&jpg_path).unwrap())
                .unwrap()
                .width,
            2
        );

        // Missing folder fails without creating directories.
        let missing = dir.join("does_not_exist").join("out.png");
        assert!(save_image_to_path(&img, &missing, OutputImageFormat::Png, &opts).is_err());
        assert!(!missing.parent().unwrap().exists());

        // Cancelled save returns Ok(false) without writing.
        let cancelled_path = dir.join("cancelled.png");
        let cancel = AtomicBool::new(true);
        let wrote = save_image_atomic_no_mkdir(
            &img,
            &cancelled_path,
            OutputImageFormat::Png,
            &opts,
            &cancel,
        )
        .unwrap();
        assert!(!wrote);
        assert!(!cancelled_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_image_atomic_skips_write_when_bytes_identical() {
        let dir = std::env::temp_dir().join(format!(
            "duckx_image_export_skip_same_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let img = sample_multichannel();
        let opts = ImageEncodeOptions::default();
        let cancel = AtomicBool::new(false);
        let path = dir.join("same.png");

        assert!(
            save_image_atomic_no_mkdir(&img, &path, OutputImageFormat::Png, &opts, &cancel)
                .unwrap()
        );
        let old_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), old_time);

        // Identical image must not touch the file or alter its mtime.
        assert!(
            save_image_atomic_no_mkdir(&img, &path, OutputImageFormat::Png, &opts, &cancel)
                .unwrap()
        );
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), old_time);

        // Mutating one pixel must overwrite and update mtime.
        let mut modified_rgba = img.rgba.to_vec();
        modified_rgba[0] = 42;
        let modified_img = DecodedImage {
            width: img.width,
            height: img.height,
            rgba: Arc::from(modified_rgba),
            extra_channels: img.extra_channels.clone(),
        };
        assert!(
            save_image_atomic_no_mkdir(
                &modified_img,
                &path,
                OutputImageFormat::Png,
                &opts,
                &cancel
            )
            .unwrap()
        );
        assert_ne!(std::fs::metadata(&path).unwrap().modified().unwrap(), old_time);
        let decoded = decode_image_bytes(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(decoded.rgba[0], 42);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
