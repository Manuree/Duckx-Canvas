//! Clean-room DPX (`.dpx`) and Kodak Cineon (`.cin`) decoders.

use std::sync::Arc;

use duckx_core::{is_cineon_bytes, is_dpx_bytes};

use crate::decode::DecodedImage;
use crate::formats::validate_dimensions;
use crate::multichannel::ImageMetadata;

fn read_u16(bytes: &[u8], off: usize, be: bool) -> Option<u16> {
    let s = bytes.get(off..off + 2)?;
    Some(if be {
        u16::from_be_bytes([s[0], s[1]])
    } else {
        u16::from_le_bytes([s[0], s[1]])
    })
}

fn read_u32(bytes: &[u8], off: usize, be: bool) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    Some(if be {
        u32::from_be_bytes([s[0], s[1], s[2], s[3]])
    } else {
        u32::from_le_bytes([s[0], s[1], s[2], s[3]])
    })
}

pub fn decode_dpx(bytes: &[u8]) -> Result<DecodedImage, String> {
    if !is_dpx_bytes(bytes) {
        return Err("Invalid DPX header".to_string());
    }
    let be = bytes.starts_with(b"SDPX");
    let data_offset = read_u32(bytes, 4, be).ok_or("Truncated DPX offset")? as usize;
    let width = read_u32(bytes, 772, be).ok_or("Truncated DPX width")?;
    let height = read_u32(bytes, 776, be).ok_or("Truncated DPX height")?;
    let descriptor = *bytes.get(800).ok_or("Truncated DPX descriptor")?;
    let bit_depth = *bytes.get(803).ok_or("Truncated DPX bit depth")?;
    let packing = read_u16(bytes, 804, be).ok_or("Truncated DPX packing")?;
    let encoding = read_u16(bytes, 806, be).ok_or("Truncated DPX encoding")?;
    if encoding != 0 {
        return Err(format!("Unsupported DPX RLE encoding: {encoding}"));
    }

    let pixels = validate_dimensions(width, height, "DPX")?;
    let data = bytes
        .get(data_offset..)
        .ok_or("DPX pixel offset out of range")?;

    let channels = match descriptor {
        6 => 1usize,
        50 => 3usize,
        51 | 52 => 4usize,
        other => return Err(format!("Unsupported DPX descriptor: {other}")),
    };

    let mut rgba = vec![255u8; pixels.checked_mul(4).ok_or("DPX RGBA overflow")?];

    match (bit_depth, channels) {
        (8, 1) => {
            if data.len() < pixels {
                return Err("Truncated 8-bit DPX luma data".to_string());
            }
            for (i, &g) in data.iter().take(pixels).enumerate() {
                let o = i * 4;
                rgba[o] = g;
                rgba[o + 1] = g;
                rgba[o + 2] = g;
                rgba[o + 3] = 255;
            }
        }
        (8, 3) => {
            let need = pixels.checked_mul(3).ok_or("DPX RGB overflow")?;
            if data.len() < need {
                return Err("Truncated 8-bit DPX RGB data".to_string());
            }
            for i in 0..pixels {
                let s = i * 3;
                let o = i * 4;
                rgba[o] = data[s];
                rgba[o + 1] = data[s + 1];
                rgba[o + 2] = data[s + 2];
                rgba[o + 3] = 255;
            }
        }
        (8, 4) => {
            let need = pixels.checked_mul(4).ok_or("DPX RGBA overflow")?;
            if data.len() < need {
                return Err("Truncated 8-bit DPX RGBA data".to_string());
            }
            if descriptor == 52 {
                // ABGR
                for i in 0..pixels {
                    let o = i * 4;
                    rgba[o] = data[o + 3];
                    rgba[o + 1] = data[o + 2];
                    rgba[o + 2] = data[o + 1];
                    rgba[o + 3] = data[o];
                }
            } else {
                rgba.copy_from_slice(&data[..need]);
            }
        }
        (10, 3) => {
            let need = pixels.checked_mul(4).ok_or("DPX 10-bit RGB overflow")?;
            if packing == 0 {
                // Tightly packed 10-bit stream
                let total_bits = pixels
                    .checked_mul(30)
                    .ok_or("DPX packed bit count overflow")?;
                let total_bytes = total_bits.div_ceil(8);
                if data.len() < total_bytes {
                    return Err("Truncated packed 10-bit DPX data".to_string());
                }
                let mut bit_pos = 0usize;
                for i in 0..pixels {
                    let mut rgb = [0u8; 3];
                    for ch in &mut rgb {
                        let byte_idx = bit_pos / 8;
                        let bit_off = bit_pos % 8;
                        let mut acc = 0u32;
                        for k in 0..3 {
                            if let Some(&b) = data.get(byte_idx + k) {
                                acc |= (b as u32) << (16 - k * 8);
                            }
                        }
                        let sample = (acc >> (14 - bit_off)) & 0x3FF;
                        *ch = (sample >> 2) as u8;
                        bit_pos += 10;
                    }
                    let o = i * 4;
                    rgba[o] = rgb[0];
                    rgba[o + 1] = rgb[1];
                    rgba[o + 2] = rgb[2];
                    rgba[o + 3] = 255;
                }
            } else {
                if data.len() < need {
                    return Err("Truncated 10-bit DPX RGB data".to_string());
                }
                for i in 0..pixels {
                    let word = read_u32(data, i * 4, be).ok_or("Truncated DPX word")?;
                    let (r, g, b) = if packing == 2 {
                        // Method B
                        (
                            ((word >> 20) & 0x3FF) >> 2,
                            ((word >> 10) & 0x3FF) >> 2,
                            (word & 0x3FF) >> 2,
                        )
                    } else {
                        // Method A (default)
                        (
                            ((word >> 22) & 0x3FF) >> 2,
                            ((word >> 12) & 0x3FF) >> 2,
                            ((word >> 2) & 0x3FF) >> 2,
                        )
                    };
                    let o = i * 4;
                    rgba[o] = r as u8;
                    rgba[o + 1] = g as u8;
                    rgba[o + 2] = b as u8;
                    rgba[o + 3] = 255;
                }
            }
        }
        (12 | 16, _) => {
            let shift = (bit_depth - 8) as u32;
            let sample_count = pixels
                .checked_mul(channels)
                .ok_or("DPX sample count overflow")?;
            let need = sample_count.checked_mul(2).ok_or("DPX 16-bit overflow")?;
            if data.len() < need {
                return Err("Truncated 12/16-bit DPX data".to_string());
            }
            for i in 0..pixels {
                let s = i * channels * 2;
                let o = i * 4;
                let read = |c: usize| -> u8 {
                    let v = read_u16(data, s + c * 2, be).unwrap_or(0);
                    (v >> shift).min(255) as u8
                };
                match channels {
                    1 => {
                        let g = read(0);
                        rgba[o] = g;
                        rgba[o + 1] = g;
                        rgba[o + 2] = g;
                        rgba[o + 3] = 255;
                    }
                    3 => {
                        rgba[o] = read(0);
                        rgba[o + 1] = read(1);
                        rgba[o + 2] = read(2);
                        rgba[o + 3] = 255;
                    }
                    _ => {
                        if descriptor == 52 {
                            rgba[o] = read(3);
                            rgba[o + 1] = read(2);
                            rgba[o + 2] = read(1);
                            rgba[o + 3] = read(0);
                        } else {
                            rgba[o] = read(0);
                            rgba[o + 1] = read(1);
                            rgba[o + 2] = read(2);
                            rgba[o + 3] = read(3);
                        }
                    }
                }
            }
        }
        _ => {
            return Err(format!(
                "Unsupported DPX bit depth {bit_depth} with {channels} channels"
            ));
        }
    }

    Ok(DecodedImage::new_rgba(width, height, Arc::<[u8]>::from(rgba)))
}

pub fn inspect_dpx_bytes(bytes: &[u8]) -> Option<ImageMetadata> {
    if !is_dpx_bytes(bytes) {
        return None;
    }
    let be = bytes.starts_with(b"SDPX");
    let width = read_u32(bytes, 772, be)?;
    let height = read_u32(bytes, 776, be)?;
    if width == 0 || height == 0 {
        return None;
    }
    let descriptor = *bytes.get(800)?;
    let bit_depth = *bytes.get(803)?;
    let (base_channels, base_channel_count, has_alpha) = match descriptor {
        6 => ("Gray", 1, false),
        50 => ("RGB", 3, false),
        51 | 52 => ("RGBA", 4, true),
        _ => ("RGB", 3, false),
    };
    Some(ImageMetadata {
        format: "DPX",
        dimensions: (width, height),
        base_channels,
        base_channel_count,
        has_alpha,
        bits_per_channel: Some(bit_depth),
        is_float: false,
        extra_channels: Vec::new(),
    })
}

pub fn decode_cineon(bytes: &[u8]) -> Result<DecodedImage, String> {
    if !is_cineon_bytes(bytes) {
        return Err("Invalid Cineon header".to_string());
    }
    let be = bytes.starts_with(&[0x80, 0x2A, 0x5F, 0xD7]);
    let data_offset = read_u32(bytes, 4, be).ok_or("Truncated Cineon offset")? as usize;
    let width = read_u32(bytes, 200, be).ok_or("Truncated Cineon width")?;
    let height = read_u32(bytes, 204, be).ok_or("Truncated Cineon height")?;
    let pixels = validate_dimensions(width, height, "Cineon")?;
    let data = bytes
        .get(data_offset..)
        .ok_or("Cineon pixel offset out of range")?;
    let need = pixels.checked_mul(4).ok_or("Cineon RGB overflow")?;
    if data.len() < need {
        return Err("Truncated Cineon pixel data".to_string());
    }

    let mut rgba = vec![255u8; need];
    for i in 0..pixels {
        let word = read_u32(data, i * 4, be).ok_or("Truncated Cineon word")?;
        let o = i * 4;
        rgba[o] = (((word >> 22) & 0x3FF) >> 2) as u8;
        rgba[o + 1] = (((word >> 12) & 0x3FF) >> 2) as u8;
        rgba[o + 2] = (((word >> 2) & 0x3FF) >> 2) as u8;
        rgba[o + 3] = 255;
    }

    Ok(DecodedImage::new_rgba(width, height, Arc::<[u8]>::from(rgba)))
}

pub fn inspect_cineon_bytes(bytes: &[u8]) -> Option<ImageMetadata> {
    if !is_cineon_bytes(bytes) {
        return None;
    }
    let be = bytes.starts_with(&[0x80, 0x2A, 0x5F, 0xD7]);
    let width = read_u32(bytes, 200, be)?;
    let height = read_u32(bytes, 204, be)?;
    if width == 0 || height == 0 {
        return None;
    }
    Some(ImageMetadata {
        format: "Cineon",
        dimensions: (width, height),
        base_channels: "RGB",
        base_channel_count: 3,
        has_alpha: false,
        bits_per_channel: Some(10),
        is_float: false,
        extra_channels: Vec::new(),
    })
}
