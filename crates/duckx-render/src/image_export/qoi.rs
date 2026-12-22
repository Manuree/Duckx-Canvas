use std::io::Cursor;

use duckx_core::OutputImageFormat;
use image::{DynamicImage, ImageFormat};

use super::{FormatEncoder, ImageEncodeOptions, rgba_image_from_decoded};
use crate::decode::DecodedImage;

pub struct QoiFormatEncoder;

impl FormatEncoder for QoiFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::Qoi
    }

    fn encode(
        &self,
        image: &DecodedImage,
        _options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_qoi(image)
    }
}

/// Encodes `image` as lossless RGBA8 QOI (Quite OK Image).
pub fn encode_qoi(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let rgba = rgba_image_from_decoded(image)?;
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba)
        .write_to(&mut out, ImageFormat::Qoi)
        .map_err(|e| format!("QOI encode failed: {e}"))?;
    Ok(out.into_inner())
}
