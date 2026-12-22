use std::io::Cursor;

use duckx_core::OutputImageFormat;
use image::{DynamicImage, ImageFormat, RgbImage};

use super::{FormatEncoder, ImageEncodeOptions, rgba_image_from_decoded, validate_image_buffers};
use crate::decode::DecodedImage;

pub struct TgaFormatEncoder;

impl FormatEncoder for TgaFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::Tga
    }

    fn encode(
        &self,
        image: &DecodedImage,
        _options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_tga(image)
    }
}

/// Encodes `image` as TGA (32-bit RGBA when transparent, 24-bit RGB when opaque).
pub fn encode_tga(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let (w, h, _) = validate_image_buffers(image)?;
    let mut out = Cursor::new(Vec::new());
    if image.has_transparency() {
        let rgba = rgba_image_from_decoded(image)?;
        DynamicImage::ImageRgba8(rgba)
            .write_to(&mut out, ImageFormat::Tga)
            .map_err(|e| format!("TGA encode failed: {e}"))?;
    } else {
        let mut rgb_bytes = Vec::with_capacity((w as usize) * (h as usize) * 3);
        for px in image.rgba.as_chunks::<4>().0 {
            rgb_bytes.push(px[0]);
            rgb_bytes.push(px[1]);
            rgb_bytes.push(px[2]);
        }
        let rgb =
            RgbImage::from_raw(w, h, rgb_bytes).ok_or_else(|| "Invalid RGB buffer".to_string())?;
        DynamicImage::ImageRgb8(rgb)
            .write_to(&mut out, ImageFormat::Tga)
            .map_err(|e| format!("TGA encode failed: {e}"))?;
    }
    Ok(out.into_inner())
}
