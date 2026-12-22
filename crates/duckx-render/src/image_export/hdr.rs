use duckx_core::OutputImageFormat;
use image::Rgb;
use image::codecs::hdr::HdrEncoder;

use super::{FormatEncoder, ImageEncodeOptions, composite_rgba_over_white, validate_image_buffers};
use crate::decode::DecodedImage;

pub struct HdrFormatEncoder;

impl FormatEncoder for HdrFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::Hdr
    }

    fn encode(
        &self,
        image: &DecodedImage,
        _options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_hdr(image)
    }
}

/// Encodes `image` as Radiance RGBE HDR (compositing transparent pixels over white).
pub fn encode_hdr(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let (w, h, _) = validate_image_buffers(image)?;
    let rgb = composite_rgba_over_white(w, h, &image.rgba)?;
    let rgb32f: Vec<Rgb<f32>> = rgb
        .pixels()
        .map(|p| Rgb([p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]))
        .collect();
    let mut out = Vec::new();
    HdrEncoder::new(&mut out)
        .encode(&rgb32f, w as usize, h as usize)
        .map_err(|e| format!("HDR encode failed: {e}"))?;
    Ok(out)
}
