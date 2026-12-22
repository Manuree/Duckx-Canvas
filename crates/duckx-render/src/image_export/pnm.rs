use duckx_core::OutputImageFormat;
use image::codecs::pnm::{PnmEncoder, PnmSubtype, SampleEncoding};
use image::{ColorType, ImageEncoder};

use super::{FormatEncoder, ImageEncodeOptions, validate_image_buffers};
use crate::decode::DecodedImage;

pub struct PnmFormatEncoder;

impl FormatEncoder for PnmFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::Pnm
    }

    fn encode(
        &self,
        image: &DecodedImage,
        _options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_pnm(image)
    }
}

/// Encodes `image` as Netpbm (PAM P7 when transparent, binary PPM P6 when opaque).
pub fn encode_pnm(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let (w, h, _) = validate_image_buffers(image)?;
    let mut out = Vec::new();
    if image.has_transparency() {
        PnmEncoder::new(&mut out)
            .with_subtype(PnmSubtype::ArbitraryMap)
            .write_image(&image.rgba, w, h, ColorType::Rgba8.into())
            .map_err(|e| format!("PNM (PAM) encode failed: {e}"))?;
    } else {
        let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
        for px in image.rgba.as_chunks::<4>().0 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        }
        PnmEncoder::new(&mut out)
            .with_subtype(PnmSubtype::Pixmap(SampleEncoding::Binary))
            .write_image(&rgb, w, h, ColorType::Rgb8.into())
            .map_err(|e| format!("PNM (PPM) encode failed: {e}"))?;
    }
    Ok(out)
}
