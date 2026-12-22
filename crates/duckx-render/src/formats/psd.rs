//! Clean-room Adobe Photoshop PSD (v1) and PSB (v2) merged-image decoder.

use std::sync::Arc;

use duckx_core::is_psd_bytes;

use crate::decode::{DecodedImage, ExtraChannel};
use crate::formats::{f32_to_u8, validate_dimensions};
use crate::multichannel::{ImageMetadata, decode_packbits, parse_photoshop_channel_irb};

const MAX_PSD_CHANNELS: usize = 24;

struct PsdHeader<'a> {
    is_psb: bool,
    channels: usize,
    width: u32,
    height: u32,
    depth: u16,
    color_mode: u16,
    palette: Option<&'a [u8]>,
    irb_names: Vec<String>,
    image_data: &'a [u8],
}

fn parse_psd_header(bytes: &[u8]) -> Result<PsdHeader<'_>, String> {
    if !is_psd_bytes(bytes) {
        return Err("Invalid PSD/PSB header".to_string());
    }
    let version = u16::from_be_bytes([bytes[4], bytes[5]]);
    let is_psb = version == 2;
    let channels = u16::from_be_bytes([bytes[12], bytes[13]]) as usize;
    let height = u32::from_be_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    let width = u32::from_be_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    let depth = u16::from_be_bytes([bytes[22], bytes[23]]);
    let color_mode = u16::from_be_bytes([bytes[24], bytes[25]]);

    if channels == 0 || channels > MAX_PSD_CHANNELS {
        return Err(format!("Unsupported PSD channel count: {channels}"));
    }
    if !matches!(depth, 8 | 16 | 32) {
        return Err(format!("Unsupported PSD bit depth: {depth}"));
    }
    let _ = validate_dimensions(width, height, if is_psb { "PSB" } else { "PSD" })?;

    let mut pos = 26usize;
    // Section 2: Color Mode Data
    let color_len = read_u32_be(bytes, pos).ok_or("Truncated PSD color mode length")? as usize;
    pos = pos
        .checked_add(4)
        .ok_or("PSD color mode offset overflow")?;
    let color_end = pos
        .checked_add(color_len)
        .ok_or("PSD color mode length overflow")?;
    let color_data = bytes
        .get(pos..color_end)
        .ok_or("Truncated PSD color mode data")?;
    let palette = if color_mode == 2 && color_data.len() >= 768 {
        Some(&color_data[..768])
    } else {
        None
    };
    pos = color_end;

    // Section 3: Image Resources (8BIM blocks)
    let irb_len = read_u32_be(bytes, pos).ok_or("Truncated PSD image resources length")? as usize;
    pos = pos.checked_add(4).ok_or("PSD IRB offset overflow")?;
    let irb_end = pos.checked_add(irb_len).ok_or("PSD IRB length overflow")?;
    let irb_data = bytes
        .get(pos..irb_end)
        .ok_or("Truncated PSD image resources")?;
    let irb_names = parse_photoshop_channel_irb(irb_data);
    pos = irb_end;

    // Section 4: Layer and Mask Information
    let layer_len = if is_psb {
        let len = read_u64_be(bytes, pos).ok_or("Truncated PSB layer section length")?;
        pos = pos.checked_add(8).ok_or("PSB layer offset overflow")?;
        usize::try_from(len).map_err(|_| "PSB layer section too large")?
    } else {
        let len = read_u32_be(bytes, pos).ok_or("Truncated PSD layer section length")? as usize;
        pos = pos.checked_add(4).ok_or("PSD layer offset overflow")?;
        len
    };
    let layer_end = pos
        .checked_add(layer_len)
        .ok_or("PSD layer section length overflow")?;
    if layer_end > bytes.len() {
        return Err("Truncated PSD layer section".to_string());
    }
    pos = layer_end;

    // Section 5: Image Data
    let image_data = bytes.get(pos..).ok_or("Missing PSD merged image data")?;
    Ok(PsdHeader {
        is_psb,
        channels,
        width,
        height,
        depth,
        color_mode,
        palette,
        irb_names,
        image_data,
    })
}

fn read_u32_be(bytes: &[u8], off: usize) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64_be(bytes: &[u8], off: usize) -> Option<u64> {
    let s = bytes.get(off..off + 8)?;
    Some(u64::from_be_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn plane_to_u8(raw: &[u8], depth: u16, pixels: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(pixels);
    match depth {
        8 => {
            if raw.len() < pixels {
                return Err("Truncated 8-bit PSD channel plane".to_string());
            }
            out.extend_from_slice(&raw[..pixels]);
        }
        16 => {
            let need = pixels.checked_mul(2).ok_or("PSD 16-bit size overflow")?;
            if raw.len() < need {
                return Err("Truncated 16-bit PSD channel plane".to_string());
            }
            for chunk in raw[..need].as_chunks::<2>().0 {
                let v = u16::from_be_bytes(*chunk);
                out.push((v >> 8) as u8);
            }
        }
        32 => {
            let need = pixels.checked_mul(4).ok_or("PSD 32-bit size overflow")?;
            if raw.len() < need {
                return Err("Truncated 32-bit PSD channel plane".to_string());
            }
            for chunk in raw[..need].as_chunks::<4>().0 {
                let v = f32::from_be_bytes(*chunk);
                out.push(f32_to_u8(v));
            }
        }
        _ => return Err(format!("Unsupported PSD bit depth: {depth}")),
    }
    Ok(out)
}

fn extra_channel_name(irb_names: &[String], name_skip: usize, idx: usize) -> String {
    irb_names
        .get(name_skip + idx)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Alpha {}", idx + 1))
}

pub fn decode_psd(bytes: &[u8]) -> Result<DecodedImage, String> {
    let header = parse_psd_header(bytes)?;
    let w = header.width as usize;
    let h = header.height as usize;
    let pixels = validate_dimensions(
        header.width,
        header.height,
        if header.is_psb { "PSB" } else { "PSD" },
    )?;
    let bpc = (header.depth / 8) as usize;
    let row_bytes = w.checked_mul(bpc).ok_or("PSD row byte overflow")?;
    let plane_bytes = row_bytes.checked_mul(h).ok_or("PSD plane byte overflow")?;

    let data = header.image_data;
    if data.len() < 2 {
        return Err("Truncated PSD image compression field".to_string());
    }
    let compression = u16::from_be_bytes([data[0], data[1]]);
    let mut pos = 2usize;

    let mut planes: Vec<Vec<u8>> = Vec::with_capacity(header.channels);
    match compression {
        0 => {
            // Raw planar
            for _ in 0..header.channels {
                let end = pos
                    .checked_add(plane_bytes)
                    .ok_or("PSD raw plane offset overflow")?;
                let raw = data.get(pos..end).ok_or("Truncated raw PSD image data")?;
                planes.push(plane_to_u8(raw, header.depth, pixels)?);
                pos = end;
            }
        }
        1 => {
            // PackBits RLE planar with per-scanline byte counts
            let total_rows = header
                .channels
                .checked_mul(h)
                .ok_or("PSD row count overflow")?;
            let count_size = if header.is_psb { 4usize } else { 2usize };
            let table_bytes = total_rows
                .checked_mul(count_size)
                .ok_or("PSD RLE table overflow")?;
            let table_end = pos
                .checked_add(table_bytes)
                .ok_or("PSD RLE table offset overflow")?;
            let table = data
                .get(pos..table_end)
                .ok_or("Truncated PSD RLE byte-count table")?;
            pos = table_end;

            let mut row_counts = Vec::with_capacity(total_rows);
            for r in 0..total_rows {
                let off = r * count_size;
                let count = if header.is_psb {
                    u32::from_be_bytes([
                        table[off],
                        table[off + 1],
                        table[off + 2],
                        table[off + 3],
                    ]) as usize
                } else {
                    u16::from_be_bytes([table[off], table[off + 1]]) as usize
                };
                row_counts.push(count);
            }

            let mut row_cursor = 0usize;
            for _ in 0..header.channels {
                let mut raw_plane = Vec::with_capacity(plane_bytes);
                for _ in 0..h {
                    let count = row_counts[row_cursor];
                    row_cursor += 1;
                    let end = pos
                        .checked_add(count)
                        .ok_or("PSD RLE row offset overflow")?;
                    let packed = data.get(pos..end).ok_or("Truncated PSD RLE scanline")?;
                    let row = decode_packbits(packed, row_bytes)
                        .ok_or("Invalid PSD PackBits scanline")?;
                    raw_plane.extend_from_slice(&row);
                    pos = end;
                }
                planes.push(plane_to_u8(&raw_plane, header.depth, pixels)?);
            }
        }
        other => return Err(format!("Unsupported PSD compression mode: {other}")),
    }

    let mut rgba = vec![255u8; pixels.checked_mul(4).ok_or("PSD RGBA overflow")?];
    let mut extra_channels = Vec::new();

    match header.color_mode {
        // Grayscale
        1 => {
            let gray = &planes[0];
            let has_alpha = header.channels >= 2;
            let alpha = has_alpha.then(|| &planes[1]);
            for i in 0..pixels {
                let g = gray[i];
                let a = alpha.map_or(255, |p| p[i]);
                let o = i * 4;
                rgba[o] = g;
                rgba[o + 1] = g;
                rgba[o + 2] = g;
                rgba[o + 3] = a;
            }
            let base = if has_alpha { 2 } else { 1 };
            let custom = header.channels.saturating_sub(base);
            let skip = usize::from(has_alpha && header.irb_names.len() == custom + 1);
            for (idx, plane) in planes.into_iter().skip(base).enumerate() {
                extra_channels.push(ExtraChannel {
                    name: extra_channel_name(&header.irb_names, skip, idx),
                    data: Arc::<[u8]>::from(plane),
                });
            }
        }
        // Indexed
        2 => {
            let pal = header
                .palette
                .ok_or("Indexed PSD missing 768-byte color palette")?;
            let indices = &planes[0];
            for (i, &index) in indices.iter().take(pixels).enumerate() {
                let idx = index as usize;
                let o = i * 4;
                rgba[o] = pal[idx];
                rgba[o + 1] = pal[256 + idx];
                rgba[o + 2] = pal[512 + idx];
                rgba[o + 3] = 255;
            }
            for (idx, plane) in planes.into_iter().skip(1).enumerate() {
                extra_channels.push(ExtraChannel {
                    name: extra_channel_name(&header.irb_names, 0, idx),
                    data: Arc::<[u8]>::from(plane),
                });
            }
        }
        // RGB
        3 => {
            if header.channels < 3 {
                return Err("RGB PSD has fewer than 3 channels".to_string());
            }
            let has_alpha = header.channels >= 4;
            let r = &planes[0];
            let g = &planes[1];
            let b = &planes[2];
            let alpha = has_alpha.then(|| &planes[3]);
            for i in 0..pixels {
                let o = i * 4;
                rgba[o] = r[i];
                rgba[o + 1] = g[i];
                rgba[o + 2] = b[i];
                rgba[o + 3] = alpha.map_or(255, |p| p[i]);
            }
            let base = if has_alpha { 4 } else { 3 };
            let custom = header.channels.saturating_sub(base);
            let skip = usize::from(has_alpha && header.irb_names.len() == custom + 1);
            for (idx, plane) in planes.into_iter().skip(base).enumerate() {
                extra_channels.push(ExtraChannel {
                    name: extra_channel_name(&header.irb_names, skip, idx),
                    data: Arc::<[u8]>::from(plane),
                });
            }
        }
        // CMYK (Photoshop stores inverted CMYK: 255 = 0% ink, 0 = 100% ink)
        4 => {
            if header.channels < 4 {
                return Err("CMYK PSD has fewer than 4 channels".to_string());
            }
            let has_alpha = header.channels >= 5;
            let c = &planes[0];
            let m = &planes[1];
            let y = &planes[2];
            let k = &planes[3];
            let alpha = has_alpha.then(|| &planes[4]);
            for i in 0..pixels {
                let kv = k[i] as u16;
                let o = i * 4;
                rgba[o] = ((c[i] as u16 * kv + 127) / 255) as u8;
                rgba[o + 1] = ((m[i] as u16 * kv + 127) / 255) as u8;
                rgba[o + 2] = ((y[i] as u16 * kv + 127) / 255) as u8;
                rgba[o + 3] = alpha.map_or(255, |p| p[i]);
            }
            let base = if has_alpha { 5 } else { 4 };
            let custom = header.channels.saturating_sub(base);
            let skip = usize::from(has_alpha && header.irb_names.len() == custom + 1);
            for (idx, plane) in planes.into_iter().skip(base).enumerate() {
                extra_channels.push(ExtraChannel {
                    name: extra_channel_name(&header.irb_names, skip, idx),
                    data: Arc::<[u8]>::from(plane),
                });
            }
        }
        other => return Err(format!("Unsupported PSD color mode: {other}")),
    }

    Ok(DecodedImage {
        width: header.width,
        height: header.height,
        rgba: Arc::<[u8]>::from(rgba),
        extra_channels,
    })
}

pub fn inspect_psd_bytes(bytes: &[u8]) -> Option<ImageMetadata> {
    if !is_psd_bytes(bytes) {
        return None;
    }
    let version = u16::from_be_bytes([bytes[4], bytes[5]]);
    let channels = u16::from_be_bytes([bytes[12], bytes[13]]) as usize;
    let height = u32::from_be_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    let width = u32::from_be_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    let depth = u16::from_be_bytes([bytes[22], bytes[23]]);
    let color_mode = u16::from_be_bytes([bytes[24], bytes[25]]);
    if width == 0 || height == 0 || channels == 0 {
        return None;
    }

    let irb_names = parse_psd_header(bytes)
        .map(|h| h.irb_names)
        .unwrap_or_default();

    let (base_channels, base_channel_count, has_alpha, extra_channels) = match color_mode {
        1 => {
            let has_alpha = channels >= 2;
            let base = if has_alpha { 2 } else { 1 };
            let custom = channels.saturating_sub(base);
            let skip = usize::from(has_alpha && irb_names.len() == custom + 1);
            let extras = (0..custom)
                .map(|i| extra_channel_name(&irb_names, skip, i))
                .collect();
            if has_alpha {
                ("Gray + A", 2, true, extras)
            } else {
                ("Gray", 1, false, extras)
            }
        }
        2 => ("Indexed", 1, false, Vec::new()),
        3 => {
            let has_alpha = channels >= 4;
            let base = if has_alpha { 4 } else { 3 };
            let custom = channels.saturating_sub(base);
            let skip = usize::from(has_alpha && irb_names.len() == custom + 1);
            let extras = (0..custom)
                .map(|i| extra_channel_name(&irb_names, skip, i))
                .collect();
            if has_alpha {
                ("RGBA", 4, true, extras)
            } else {
                ("RGB", 3, false, extras)
            }
        }
        4 => {
            let has_alpha = channels >= 5;
            let base = if has_alpha { 5 } else { 4 };
            let custom = channels.saturating_sub(base);
            let skip = usize::from(has_alpha && irb_names.len() == custom + 1);
            let extras = (0..custom)
                .map(|i| extra_channel_name(&irb_names, skip, i))
                .collect();
            if has_alpha {
                ("CMYK + A", 5, true, extras)
            } else {
                ("CMYK", 4, false, extras)
            }
        }
        _ => ("", channels, false, Vec::new()),
    };

    Some(ImageMetadata {
        format: if version == 2 { "PSB" } else { "PSD" },
        dimensions: (width, height),
        base_channels,
        base_channel_count,
        has_alpha,
        bits_per_channel: u8::try_from(depth).ok(),
        is_float: depth == 32,
        extra_channels,
    })
}
