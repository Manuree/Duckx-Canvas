//! Clean-room Portable Float Map (`.pfm`) decoder.

use std::sync::Arc;

use duckx_core::parse_pfm_header;

use crate::decode::DecodedImage;
use crate::formats::{f32_to_u8, validate_dimensions};
use crate::multichannel::ImageMetadata;

fn read_f32(bytes: &[u8], off: usize, big_endian: bool) -> f32 {
    let arr = [bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]];
    if big_endian {
        f32::from_be_bytes(arr)
    } else {
        f32::from_le_bytes(arr)
    }
}

pub fn decode_pfm(bytes: &[u8]) -> Result<DecodedImage, String> {
    let (channels, width, height, scale, data_offset) =
        parse_pfm_header(bytes).ok_or("Invalid PFM header")?;
    let pixels = validate_dimensions(width, height, "PFM")?;
    let big_endian = scale > 0.0;
    let abs_scale = scale.abs();
    let ch = channels as usize;
    let row_bytes = (width as usize)
        .checked_mul(ch)
        .and_then(|v| v.checked_mul(4))
        .ok_or("PFM row size overflow")?;
    let total_bytes = row_bytes
        .checked_mul(height as usize)
        .ok_or("PFM data size overflow")?;
    let data = bytes
        .get(data_offset..data_offset.checked_add(total_bytes).ok_or("PFM offset overflow")?)
        .ok_or("Truncated PFM pixel data")?;

    let w = width as usize;
    let h = height as usize;
    let mut rgba = vec![255u8; pixels.checked_mul(4).ok_or("PFM RGBA overflow")?];

    // PFM scanlines are stored bottom-to-top.
    for y in 0..h {
        let src_row = (h - 1 - y) * row_bytes;
        for x in 0..w {
            let dst = (y * w + x) * 4;
            let src = src_row + x * ch * 4;
            if ch == 3 {
                rgba[dst] = f32_to_u8(read_f32(data, src, big_endian) * abs_scale);
                rgba[dst + 1] = f32_to_u8(read_f32(data, src + 4, big_endian) * abs_scale);
                rgba[dst + 2] = f32_to_u8(read_f32(data, src + 8, big_endian) * abs_scale);
            } else {
                let g = f32_to_u8(read_f32(data, src, big_endian) * abs_scale);
                rgba[dst] = g;
                rgba[dst + 1] = g;
                rgba[dst + 2] = g;
            }
            rgba[dst + 3] = 255;
        }
    }

    Ok(DecodedImage::new_rgba(width, height, Arc::<[u8]>::from(rgba)))
}

pub fn inspect_pfm_bytes(bytes: &[u8]) -> Option<ImageMetadata> {
    let (channels, width, height, _, _) = parse_pfm_header(bytes)?;
    let base_channels = if channels == 3 { "RGB" } else { "Gray" };
    Some(ImageMetadata {
        format: "PFM",
        dimensions: (width, height),
        base_channels,
        base_channel_count: channels as usize,
        has_alpha: false,
        bits_per_channel: Some(32),
        is_float: true,
        extra_channels: Vec::new(),
    })
}
