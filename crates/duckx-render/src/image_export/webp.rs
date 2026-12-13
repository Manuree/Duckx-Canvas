use std::io::Cursor;

use duckx_core::OutputImageFormat;
use image::{DynamicImage, ImageFormat};

use super::{FormatEncoder, ImageEncodeOptions, rgba_image_from_decoded};
use crate::decode::DecodedImage;

pub struct WebpFormatEncoder;

impl FormatEncoder for WebpFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::WebP
    }

    fn encode(
        &self,
        image: &DecodedImage,
        _options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_webp(image)
    }
}

/// Encodes `image` as RGBA8 WebP.
pub fn encode_webp(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let rgba = rgba_image_from_decoded(image)?;
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba)
        .write_to(&mut out, ImageFormat::WebP)
        .map_err(|e| format!("WebP encode failed: {e}"))?;
    Ok(out.into_inner())
}
