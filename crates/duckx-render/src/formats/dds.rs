//! DDS decoder wrapping `image`'s DXT1/3/5 support with uncompressed legacy & DX10 fallback.

use std::sync::Arc;

use duckx_core::is_dds_bytes;

use crate::decode::DecodedImage;
use crate::formats::validate_dimensions;
use crate::multichannel::ImageMetadata;

const DDPF_ALPHAPIXELS: u32 = 0x1;
const DDPF_FOURCC: u32 = 0x4;
const DDPF_RGB: u32 = 0x40;
const DDPF_LUMINANCE: u32 = 0x20000;

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn mask_to_u8(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max_val = mask >> shift;
    if max_val == 0 {
        return 0;
    }
    let raw = (pixel & mask) >> shift;
    ((raw as u64 * 255 + (max_val as u64 / 2)) / max_val as u64).min(255) as u8
}

pub fn decode_dds(bytes: &[u8]) -> Result<DecodedImage, String> {
    if !is_dds_bytes(bytes) {
        return Err("Invalid DDS header".to_string());
    }
    if let Ok(img) = image::load_from_memory_with_format(bytes, image::ImageFormat::Dds) {
        let rgba = img.to_rgba8();
        return Ok(DecodedImage::new_rgba(
            rgba.width(),
            rgba.height(),
            Arc::<[u8]>::from(rgba.into_raw()),
        ));
    }
    decode_dds_uncompressed(bytes)
}

fn decode_dds_uncompressed(bytes: &[u8]) -> Result<DecodedImage, String> {
    let height = read_u32_le(bytes, 12).ok_or("Truncated DDS height")?;
    let width = read_u32_le(bytes, 16).ok_or("Truncated DDS width")?;
    let pixels = validate_dimensions(width, height, "DDS")?;

    let pf_flags = read_u32_le(bytes, 80).ok_or("Truncated DDS pixel format flags")?;
    let fourcc = bytes.get(84..88).ok_or("Truncated DDS FourCC")?;
    let rgb_bit_count = read_u32_le(bytes, 88).ok_or("Truncated DDS bit count")?;
    let r_mask = read_u32_le(bytes, 92).ok_or("Truncated DDS R mask")?;
    let g_mask = read_u32_le(bytes, 96).ok_or("Truncated DDS G mask")?;
    let b_mask = read_u32_le(bytes, 100).ok_or("Truncated DDS B mask")?;
    let a_mask = read_u32_le(bytes, 104).ok_or("Truncated DDS A mask")?;

    let mut rgba = vec![255u8; pixels.checked_mul(4).ok_or("DDS RGBA overflow")?];

    if (pf_flags & DDPF_FOURCC) != 0 && fourcc == b"DX10" {
        if bytes.len() < 148 {
            return Err("Truncated DX10 DDS header".to_string());
        }
        let dxgi_format = read_u32_le(bytes, 128).ok_or("Truncated DXGI format")?;
        let data = &bytes[148..];
        match dxgi_format {
            // R8G8B8A8_UNORM | R8G8B8A8_UNORM_SRGB
            28 | 29 => {
                let need = pixels.checked_mul(4).ok_or("DDS overflow")?;
                if data.len() < need {
                    return Err("Truncated DX10 RGBA8 DDS data".to_string());
                }
                rgba.copy_from_slice(&data[..need]);
            }
            // B8G8R8A8_UNORM | B8G8R8A8_UNORM_SRGB
            87 | 91 => {
                let need = pixels.checked_mul(4).ok_or("DDS overflow")?;
                if data.len() < need {
                    return Err("Truncated DX10 BGRA8 DDS data".to_string());
                }
                for i in 0..pixels {
                    let o = i * 4;
                    rgba[o] = data[o + 2];
                    rgba[o + 1] = data[o + 1];
                    rgba[o + 2] = data[o];
                    rgba[o + 3] = data[o + 3];
                }
            }
            // B8G8R8X8_UNORM
            88 => {
                let need = pixels.checked_mul(4).ok_or("DDS overflow")?;
                if data.len() < need {
                    return Err("Truncated DX10 BGRX8 DDS data".to_string());
                }
                for i in 0..pixels {
                    let o = i * 4;
                    rgba[o] = data[o + 2];
                    rgba[o + 1] = data[o + 1];
                    rgba[o + 2] = data[o];
                    rgba[o + 3] = 255;
                }
            }
            // R8_UNORM
            61 => {
                if data.len() < pixels {
                    return Err("Truncated DX10 R8 DDS data".to_string());
                }
                for (i, &g) in data.iter().take(pixels).enumerate() {
                    let o = i * 4;
                    rgba[o] = g;
                    rgba[o + 1] = g;
                    rgba[o + 2] = g;
                    rgba[o + 3] = 255;
                }
            }
            other => return Err(format!("Unsupported DX10 DDS format: {other}")),
        }
        return Ok(DecodedImage::new_rgba(width, height, Arc::<[u8]>::from(rgba)));
    }

    let data = &bytes[128..];
    if (pf_flags & DDPF_RGB) != 0 {
        let bpp = (rgb_bit_count / 8) as usize;
        if !matches!(bpp, 3 | 4) {
            return Err(format!("Unsupported uncompressed DDS bit depth: {rgb_bit_count}"));
        }
        let need = pixels.checked_mul(bpp).ok_or("DDS overflow")?;
        if data.len() < need {
            return Err("Truncated uncompressed DDS pixel data".to_string());
        }
        let has_alpha = (pf_flags & DDPF_ALPHAPIXELS) != 0 && a_mask != 0;
        for i in 0..pixels {
            let s = i * bpp;
            let px = if bpp == 4 {
                u32::from_le_bytes([data[s], data[s + 1], data[s + 2], data[s + 3]])
            } else {
                u32::from_le_bytes([data[s], data[s + 1], data[s + 2], 0])
            };
            let o = i * 4;
            rgba[o] = mask_to_u8(px, r_mask);
            rgba[o + 1] = mask_to_u8(px, g_mask);
            rgba[o + 2] = mask_to_u8(px, b_mask);
            rgba[o + 3] = if has_alpha {
                mask_to_u8(px, a_mask)
            } else {
                255
            };
        }
        return Ok(DecodedImage::new_rgba(width, height, Arc::<[u8]>::from(rgba)));
    }

    if (pf_flags & DDPF_LUMINANCE) != 0 {
        let bpp = (rgb_bit_count / 8) as usize;
        if !matches!(bpp, 1 | 2) {
            return Err(format!("Unsupported luminance DDS bit depth: {rgb_bit_count}"));
        }
        let need = pixels.checked_mul(bpp).ok_or("DDS overflow")?;
        if data.len() < need {
            return Err("Truncated luminance DDS pixel data".to_string());
        }
        let has_alpha = bpp == 2 && (pf_flags & DDPF_ALPHAPIXELS) != 0 && a_mask != 0;
        for i in 0..pixels {
            let g = data[i * bpp];
            let a = if has_alpha { data[i * bpp + 1] } else { 255 };
            let o = i * 4;
            rgba[o] = g;
            rgba[o + 1] = g;
            rgba[o + 2] = g;
            rgba[o + 3] = a;
        }
        return Ok(DecodedImage::new_rgba(width, height, Arc::<[u8]>::from(rgba)));
    }

    Err("Unsupported DDS pixel format".to_string())
}

pub fn inspect_dds_bytes(bytes: &[u8]) -> Option<ImageMetadata> {
    if !is_dds_bytes(bytes) {
        return None;
    }
    let height = read_u32_le(bytes, 12)?;
    let width = read_u32_le(bytes, 16)?;
    if width == 0 || height == 0 {
        return None;
    }
    let pf_flags = read_u32_le(bytes, 80)?;
    let fourcc = bytes.get(84..88)?;
    let a_mask = read_u32_le(bytes, 104)?;
    let has_alpha = if (pf_flags & DDPF_FOURCC) != 0 && fourcc == b"DX10" {
        let dxgi = read_u32_le(bytes, 128).unwrap_or(0);
        matches!(dxgi, 28 | 29 | 87 | 91)
    } else if (pf_flags & DDPF_FOURCC) != 0 {
        matches!(fourcc, b"DXT1" | b"DXT2" | b"DXT3" | b"DXT4" | b"DXT5")
    } else {
        (pf_flags & DDPF_ALPHAPIXELS) != 0 && a_mask != 0
    };
    let (base_channels, base_channel_count) = if has_alpha { ("RGBA", 4) } else { ("RGB", 3) };
    Some(ImageMetadata {
        format: "DDS",
        dimensions: (width, height),
        base_channels,
        base_channel_count,
        has_alpha,
        bits_per_channel: Some(8),
        is_float: false,
        extra_channels: Vec::new(),
    })
}
