use std::io::Cursor;

use duckx_core::OutputImageFormat;
use image::DynamicImage;

use super::{FormatEncoder, ImageEncodeOptions, composite_rgba_over_white, validate_image_buffers};
use crate::decode::DecodedImage;

pub struct JpegFormatEncoder;

impl FormatEncoder for JpegFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::Jpeg
    }

    fn encode(
        &self,
        image: &DecodedImage,
        options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_jpeg(image, options.jpeg_quality)
    }
}

/// Encodes `image` as JPEG (`quality` clamped to `1..=100`), compositing transparent pixels over white.
pub fn encode_jpeg(image: &DecodedImage, quality: u8) -> Result<Vec<u8>, String> {
    let (w, h, _) = validate_image_buffers(image)?;
    let rgb = composite_rgba_over_white(w, h, &image.rgba)?;
    let mut out = Cursor::new(Vec::new());
    let mut encoder =
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    encoder
        .encode_image(&DynamicImage::ImageRgb8(rgb))
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(out.into_inner())
}
