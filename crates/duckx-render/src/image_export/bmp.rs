use std::io::Cursor;

use duckx_core::OutputImageFormat;
use image::{DynamicImage, ImageFormat};

use super::{FormatEncoder, ImageEncodeOptions, rgba_image_from_decoded};
use crate::decode::DecodedImage;

pub struct BmpFormatEncoder;

impl FormatEncoder for BmpFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::Bmp
    }

    fn encode(
        &self,
        image: &DecodedImage,
        _options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_bmp(image)
    }
}

/// Encodes `image` as BMP.
pub fn encode_bmp(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let rgba = rgba_image_from_decoded(image)?;
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba)
        .write_to(&mut out, ImageFormat::Bmp)
        .map_err(|e| format!("BMP encode failed: {e}"))?;
    Ok(out.into_inner())
}
