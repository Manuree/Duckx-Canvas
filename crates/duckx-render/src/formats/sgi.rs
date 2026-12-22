//! Clean-room SGI / Iris (`.sgi`, `.rgb`, `.rgba`, `.bw`, `.int`, `.inta`) decoder.

use std::sync::Arc;

use duckx_core::is_sgi_bytes;

use crate::decode::DecodedImage;
use crate::formats::validate_dimensions;
use crate::multichannel::ImageMetadata;

fn decode_sgi_rle_row(src: &[u8], width: usize, bpc: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(width);
    let mut i = 0usize;
    if bpc == 1 {
        while out.len() < width {
            let pixel = *src.get(i).ok_or("Truncated SGI RLE stream")?;
            i += 1;
            let count = (pixel & 0x7F) as usize;
            if count == 0 {
                break;
            }
            if pixel & 0x80 != 0 {
                let end = i.checked_add(count).ok_or("SGI RLE overflow")?;
                let slice = src.get(i..end).ok_or("Truncated SGI RLE literal run")?;
                let take = (width - out.len()).min(count);
                out.extend_from_slice(&slice[..take]);
                i = end;
            } else {
                let val = *src.get(i).ok_or("Truncated SGI RLE repeat byte")?;
                i += 1;
                let take = (width - out.len()).min(count);
                out.resize(out.len() + take, val);
            }
        }
    } else {
        while out.len() < width {
            let hi = *src.get(i).ok_or("Truncated SGI 16-bit RLE stream")?;
            let lo = *src.get(i + 1).ok_or("Truncated SGI 16-bit RLE stream")?;
            i += 2;
            let pixel = u16::from_be_bytes([hi, lo]);
            let count = (pixel & 0x7F) as usize;
            if count == 0 {
                break;
            }
            if pixel & 0x80 != 0 {
                let take = (width - out.len()).min(count);
                for _ in 0..take {
                    let sh = *src.get(i).ok_or("Truncated SGI 16-bit RLE literal")?;
                    let _sl = *src.get(i + 1).ok_or("Truncated SGI 16-bit RLE literal")?;
                    i += 2;
                    out.push(sh);
                }
                if count > take {
                    i = i
                        .checked_add((count - take) * 2)
                        .ok_or("SGI RLE skip overflow")?;
                }
            } else {
                let sh = *src.get(i).ok_or("Truncated SGI 16-bit RLE repeat")?;
                let _sl = *src.get(i + 1).ok_or("Truncated SGI 16-bit RLE repeat")?;
                i += 2;
                let take = (width - out.len()).min(count);
                out.resize(out.len() + take, sh);
            }
        }
    }
    out.resize(width, 0);
    Ok(out)
}

pub fn decode_sgi(bytes: &[u8]) -> Result<DecodedImage, String> {
    if !is_sgi_bytes(bytes) {
        return Err("Invalid SGI header".to_string());
    }
    let storage = bytes[2];
    let bpc = bytes[3];
    let width = u16::from_be_bytes([bytes[6], bytes[7]]) as u32;
    let height = u16::from_be_bytes([bytes[8], bytes[9]]) as u32;
    let zsize = u16::from_be_bytes([bytes[10], bytes[11]]) as usize;
    let pixels = validate_dimensions(width, height, "SGI")?;
    let w = width as usize;
    let h = height as usize;

    let mut planes: Vec<Vec<u8>> = vec![vec![0u8; pixels]; zsize];
    if storage == 0 {
        let mut pos = 512usize;
        let row_bytes = w
            .checked_mul(bpc as usize)
            .ok_or("SGI row size overflow")?;
        for plane in &mut planes {
            for y in 0..h {
                let dst_y = h - 1 - y;
                let end = pos.checked_add(row_bytes).ok_or("SGI offset overflow")?;
                let row = bytes.get(pos..end).ok_or("Truncated SGI image data")?;
                let dst_row = &mut plane[dst_y * w..(dst_y + 1) * w];
                if bpc == 1 {
                    dst_row.copy_from_slice(row);
                } else {
                    for x in 0..w {
                        dst_row[x] = row[x * 2];
                    }
                }
                pos = end;
            }
        }
    } else {
        let rows_total = h.checked_mul(zsize).ok_or("SGI RLE row count overflow")?;
        let table_bytes = rows_total
            .checked_mul(4)
            .ok_or("SGI RLE table overflow")?;
        let start_table_off = 512usize;
        let len_table_off = start_table_off
            .checked_add(table_bytes)
            .ok_or("SGI RLE table offset overflow")?;
        let len_table_end = len_table_off
            .checked_add(table_bytes)
            .ok_or("SGI RLE table end overflow")?;
        if len_table_end > bytes.len() {
            return Err("Truncated SGI RLE offset tables".to_string());
        }
        for (c, plane) in planes.iter_mut().enumerate() {
            for y in 0..h {
                let idx = (c * h + y) * 4;
                let off = u32::from_be_bytes([
                    bytes[start_table_off + idx],
                    bytes[start_table_off + idx + 1],
                    bytes[start_table_off + idx + 2],
                    bytes[start_table_off + idx + 3],
                ]) as usize;
                let len = u32::from_be_bytes([
                    bytes[len_table_off + idx],
                    bytes[len_table_off + idx + 1],
                    bytes[len_table_off + idx + 2],
                    bytes[len_table_off + idx + 3],
                ]) as usize;
                let end = off.checked_add(len).ok_or("SGI RLE row overflow")?;
                let slice = bytes.get(off..end).ok_or("Truncated SGI RLE row")?;
                let decoded_row = decode_sgi_rle_row(slice, w, bpc)?;
                let dst_y = h - 1 - y;
                plane[dst_y * w..(dst_y + 1) * w].copy_from_slice(&decoded_row);
            }
        }
    }

    let mut rgba = vec![255u8; pixels.checked_mul(4).ok_or("SGI RGBA overflow")?];
    match zsize {
        1 => {
            for (i, &g) in planes[0].iter().take(pixels).enumerate() {
                let o = i * 4;
                rgba[o] = g;
                rgba[o + 1] = g;
                rgba[o + 2] = g;
                rgba[o + 3] = 255;
            }
        }
        2 => {
            for i in 0..pixels {
                let g = planes[0][i];
                let o = i * 4;
                rgba[o] = g;
                rgba[o + 1] = g;
                rgba[o + 2] = g;
                rgba[o + 3] = planes[1][i];
            }
        }
        3 => {
            for i in 0..pixels {
                let o = i * 4;
                rgba[o] = planes[0][i];
                rgba[o + 1] = planes[1][i];
                rgba[o + 2] = planes[2][i];
                rgba[o + 3] = 255;
            }
        }
        _ => {
            for i in 0..pixels {
                let o = i * 4;
                rgba[o] = planes[0][i];
                rgba[o + 1] = planes[1][i];
                rgba[o + 2] = planes[2][i];
                rgba[o + 3] = planes[3][i];
            }
        }
    }

    Ok(DecodedImage::new_rgba(width, height, Arc::<[u8]>::from(rgba)))
}

pub fn inspect_sgi_bytes(bytes: &[u8]) -> Option<ImageMetadata> {
    if !is_sgi_bytes(bytes) {
        return None;
    }
    let bpc = bytes[3];
    let width = u16::from_be_bytes([bytes[6], bytes[7]]) as u32;
    let height = u16::from_be_bytes([bytes[8], bytes[9]]) as u32;
    let zsize = u16::from_be_bytes([bytes[10], bytes[11]]) as usize;
    let (base_channels, has_alpha) = match zsize {
        1 => ("Gray", false),
        2 => ("Gray + A", true),
        3 => ("RGB", false),
        _ => ("RGBA", true),
    };
    Some(ImageMetadata {
        format: "SGI",
        dimensions: (width, height),
        base_channels,
        base_channel_count: zsize,
        has_alpha,
        bits_per_channel: Some(bpc * 8),
        is_float: false,
        extra_channels: Vec::new(),
    })
}
