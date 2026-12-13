use std::io::Cursor;

use duckx_core::OutputImageFormat;
use image::{DynamicImage, ImageFormat};

use super::{FormatEncoder, ImageEncodeOptions, rgba_image_from_decoded};
use crate::decode::DecodedImage;

pub struct PngFormatEncoder;

impl FormatEncoder for PngFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::Png
    }

    fn encode(
        &self,
        image: &DecodedImage,
        _options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_png(image)
    }
}

/// Encodes `image` as lossless RGBA8 PNG.
pub fn encode_png(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let rgba = rgba_image_from_decoded(image)?;
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba)
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(out.into_inner())
}
