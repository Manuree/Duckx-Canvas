//! Multi-channel TIFF and OpenEXR encoding/decoding for game-dev channel packing.
//!
//! Standard formats (`png`, `jpg`, `webp`, etc.) only hold RGBA. TIFF and EXR
//! preserve arbitrary extra channels (`Alpha 1`, `Roughness`, `Metallic`, ...):
//! - TIFF writes RGB + `ExtraSamples` (`Unspecified = 0` for custom channels;
//!   `UnassociatedAlpha = 2` before custom channels when transparent) plus Adobe
//!   Photoshop Tag `34377` (`8BIM` resources `1006`, `1045`, `1077`, `1053`)
//!   matching Photoshop 27 / `storytold/photocraft` conventions.
//! - EXR writes native named channels (`R`, `G`, `B`, `A`, plus custom channels)
//!   with ZIP16 lossless float16 compression.

use std::io::{Cursor, Read};
use std::sync::Arc;

use flate2::read::ZlibDecoder;
use tiff::decoder::Decoder as TiffDecoder;
use tiff::tags::{ByteOrder, Tag};

use crate::decode::{DecodedImage, ExtraChannel};

pub(crate) const TAG_PHOTOSHOP_IRB: u16 = 34377;
pub(crate) const IRB_SIGNATURE: &[u8; 4] = b"8BIM";
pub(crate) const IRB_ALPHA_NAMES_ASCII: u16 = 0x03EE;
pub(crate) const IRB_ALPHA_NAMES_UNICODE: u16 = 0x0415;
pub(crate) const IRB_ALPHA_IDENTIFIERS: u16 = 0x041D;
pub(crate) const IRB_DISPLAY_INFO: u16 = 0x0435;
pub(crate) const MAX_TIFF_TOTAL_SAMPLES: usize = 20;

pub(crate) const EXR_ATTR_CHANNEL_MAP: &str = "duckx_extra_channels";
pub(crate) const EXR_ATTR_CUSTOM_KIND: &str = "duckx_ch_v1";

pub fn is_tiff_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"II\x2A\x00")
        || bytes.starts_with(b"MM\x00\x2A")
        || bytes.starts_with(b"II\x2B\x00")
        || bytes.starts_with(b"MM\x00\x2B")
}

pub fn is_exr_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x76, 0x2F, 0x31, 0x01])
}

/// Reads pixel `(width, height)` from any supported image format including multi-channel TIFF/EXR.
pub fn image_dimensions_from_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    if let Some(dims) = duckx_core::image_dimensions_from_bytes(bytes) {
        return Some(dims);
    }
    if is_tiff_bytes(bytes)
        && let Ok(mut dec) = TiffDecoder::new(Cursor::new(bytes))
        && let Ok(dims) = dec.dimensions()
    {
        return Some(dims);
    }
    if is_exr_bytes(bytes)
        && let Ok(meta) = exr::meta::MetaData::read_from_buffered(Cursor::new(bytes), false)
        && let Some(header) = meta.headers.first()
    {
        return Some((header.layer_size.0 as u32, header.layer_size.1 as u32));
    }
    None
}

/// Decodes any supported image format, preserving extra channels on TIFF, EXR, and PSD/PSB files.
pub fn decode_image_bytes(bytes: &[u8]) -> Result<DecodedImage, String> {
    if is_tiff_bytes(bytes) {
        return decode_tiff(bytes);
    }
    if is_exr_bytes(bytes) {
        return decode_exr(bytes);
    }
    if duckx_core::is_psd_bytes(bytes) {
        return crate::formats::psd::decode_psd(bytes);
    }
    if duckx_core::is_sgi_bytes(bytes) {
        return crate::formats::sgi::decode_sgi(bytes);
    }
    if duckx_core::is_dpx_bytes(bytes) {
        return crate::formats::dpx::decode_dpx(bytes);
    }
    if duckx_core::is_cineon_bytes(bytes) {
        return crate::formats::dpx::decode_cineon(bytes);
    }
    if duckx_core::is_pfm_bytes(bytes) {
        return crate::formats::pfm::decode_pfm(bytes);
    }
    if duckx_core::is_dds_bytes(bytes) {
        return crate::formats::dds::decode_dds(bytes);
    }
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba_img = img.to_rgba8();
            Ok(DecodedImage::new_rgba(
                rgba_img.width(),
                rgba_img.height(),
                Arc::<[u8]>::from(rgba_img.into_raw()),
            ))
        }
        Err(first_err) => {
            if duckx_core::is_tga_bytes(bytes) {
                let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Tga)
                    .map_err(|e| format!("TGA decode failed: {e}"))?;
                let rgba_img = img.to_rgba8();
                return Ok(DecodedImage::new_rgba(
                    rgba_img.width(),
                    rgba_img.height(),
                    Arc::<[u8]>::from(rgba_img.into_raw()),
                ));
            }
            Err(first_err.to_string())
        }
    }
}

// ============================================================================
// Photoshop Image Resource Block (TIFF Tag 34377) parsing for custom channel names
// ============================================================================

pub(crate) fn parse_photoshop_channel_irb(data: &[u8]) -> Vec<String> {
    let mut ascii_names: Option<Vec<String>> = None;
    let mut unicode_names: Option<Vec<String>> = None;
    let mut pos = 0usize;
    while pos + 12 <= data.len() {
        if &data[pos..pos + 4] != IRB_SIGNATURE {
            break;
        }
        let resource_id = u16::from_be_bytes([data[pos + 4], data[pos + 5]]);
        pos += 6;
        if pos >= data.len() {
            break;
        }
        let name_len = data[pos] as usize;
        pos += 1;
        // Pascal string length + content is padded to even total bytes.
        let padded_name = if (1 + name_len) % 2 == 0 {
            name_len
        } else {
            name_len + 1
        };
        if pos + padded_name + 4 > data.len() {
            break;
        }
        pos += padded_name;
        let size =
            u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
        pos += 4;
        if pos + size > data.len() {
            break;
        }
        let payload = &data[pos..pos + size];
        pos += size;
        if size % 2 == 1 && pos < data.len() {
            pos += 1;
        }

        match resource_id {
            IRB_ALPHA_NAMES_ASCII => {
                ascii_names = Some(parse_pascal_channel_names(payload));
            }
            IRB_ALPHA_NAMES_UNICODE => {
                unicode_names = Some(parse_unicode_channel_names(payload));
            }
            _ => {}
        }
    }
    unicode_names.or(ascii_names).unwrap_or_default()
}

fn parse_pascal_channel_names(payload: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < payload.len() {
        let len = payload[pos] as usize;
        pos += 1;
        if pos + len > payload.len() {
            break;
        }
        let s = String::from_utf8_lossy(&payload[pos..pos + len])
            .trim_end_matches('\0')
            .to_string();
        out.push(s);
        pos += len;
    }
    out
}

fn parse_unicode_channel_names(payload: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 4 <= payload.len() {
        let count = u32::from_be_bytes([
            payload[pos],
            payload[pos + 1],
            payload[pos + 2],
            payload[pos + 3],
        ]) as usize;
        pos += 4;
        let byte_len = count.saturating_mul(2);
        if pos + byte_len > payload.len() {
            break;
        }
        let mut units = Vec::with_capacity(count);
        for chunk in payload[pos..pos + byte_len].chunks_exact(2) {
            units.push(u16::from_be_bytes([chunk[0], chunk[1]]));
        }
        while units.last() == Some(&0) {
            units.pop();
        }
        out.push(String::from_utf16_lossy(&units));
        pos += byte_len;
    }
    out
}

// ============================================================================
// Multi-channel TIFF Decoder
// ============================================================================

fn decode_tiff(bytes: &[u8]) -> Result<DecodedImage, String> {
    let mut dec =
        TiffDecoder::new(Cursor::new(bytes)).map_err(|e| format!("TIFF open failed: {e}"))?;
    let (width, height) = dec
        .dimensions()
        .map_err(|e| format!("TIFF dimensions failed: {e}"))?;
    let byte_order = dec.byte_order();
    let photometric = dec
        .find_tag_unsigned::<u16>(Tag::PhotometricInterpretation)
        .ok()
        .flatten()
        .unwrap_or(1);
    let samples = dec
        .find_tag_unsigned::<u16>(Tag::SamplesPerPixel)
        .ok()
        .flatten()
        .unwrap_or(1);
    let extra_samples = dec
        .find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)
        .ok()
        .flatten()
        .unwrap_or_default();
    let bits_per_sample = dec
        .find_tag_unsigned_vec::<u16>(Tag::BitsPerSample)
        .ok()
        .flatten()
        .unwrap_or_else(|| vec![1]);
    let sample_formats = dec
        .find_tag_unsigned_vec::<u16>(Tag::SampleFormat)
        .ok()
        .flatten()
        .unwrap_or_else(|| vec![1]);
    let compression = dec
        .find_tag_unsigned::<u16>(Tag::Compression)
        .ok()
        .flatten()
        .unwrap_or(1);
    let predictor = dec
        .find_tag_unsigned::<u16>(Tag::Predictor)
        .ok()
        .flatten()
        .unwrap_or(1);
    let planar = dec
        .find_tag_unsigned::<u16>(Tag::PlanarConfiguration)
        .ok()
        .flatten()
        .unwrap_or(1);

    let irb_names = match dec.find_tag(Tag::Unknown(TAG_PHOTOSHOP_IRB)) {
        Ok(Some(val)) => val
            .into_u8_vec()
            .map(|bytes| parse_photoshop_channel_irb(&bytes))
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let bps = bits_per_sample.first().copied().unwrap_or(8);
    let uniform_bits = bits_per_sample.iter().all(|&b| b == bps);
    let uniform_uint = sample_formats.iter().all(|&f| f == 1);
    let needs_custom_decode = photometric == 2
        && samples > 3
        && uniform_bits
        && (bps == 8 || bps == 16)
        && uniform_uint
        && (samples > 4 || !irb_names.is_empty() || extra_samples.first() == Some(&0));

    if needs_custom_decode
        && let Some(decoded) = decode_tiff_rgb_multichannel(
            bytes,
            &mut dec,
            TiffRawSpec {
                width,
                height,
                samples,
                bps: bps as u8,
                byte_order,
                compression,
                predictor,
                planar,
                extra_samples: &extra_samples,
                irb_names: &irb_names,
            },
        )
    {
        return Ok(decoded);
    }

    let fallback =
        image::load_from_memory(bytes).map_err(|e| format!("TIFF decode failed: {e}"))?;
    let rgba_img = fallback.to_rgba8();
    Ok(DecodedImage::new_rgba(
        rgba_img.width(),
        rgba_img.height(),
        Arc::<[u8]>::from(rgba_img.into_raw()),
    ))
}

struct TiffRawSpec<'a> {
    width: u32,
    height: u32,
    samples: u16,
    bps: u8,
    byte_order: ByteOrder,
    compression: u16,
    predictor: u16,
    planar: u16,
    extra_samples: &'a [u16],
    irb_names: &'a [String],
}

fn decode_tiff_rgb_multichannel<R: Read + std::io::Seek>(
    file_bytes: &[u8],
    dec: &mut TiffDecoder<R>,
    spec: TiffRawSpec<'_>,
) -> Option<DecodedImage> {
    if spec.width == 0 || spec.height == 0 || (spec.planar != 1 && spec.planar != 2) {
        return None;
    }
    if spec.predictor != 1 && spec.predictor != 2 {
        return None;
    }
    if !matches!(spec.compression, 1 | 5 | 8 | 0x80B2 | 32773) {
        return None;
    }

    let w = spec.width as usize;
    let h = spec.height as usize;
    let total_samples = spec.samples as usize;
    let bytes_per_sample = (spec.bps / 8) as usize;
    let planes = if spec.planar == 2 { total_samples } else { 1 };
    let samples_per_plane = if spec.planar == 2 { 1 } else { total_samples };

    let mut interleaved = vec![0u8; w.checked_mul(h)?.checked_mul(total_samples)?];

    let has_strips = dec
        .find_tag_unsigned_vec::<u64>(Tag::StripOffsets)
        .ok()
        .flatten()
        .is_some();

    if has_strips {
        let offsets = dec.find_tag_unsigned_vec::<u64>(Tag::StripOffsets).ok()??;
        let counts = dec
            .find_tag_unsigned_vec::<u64>(Tag::StripByteCounts)
            .ok()??;
        let rows_per_strip = dec
            .find_tag_unsigned::<u32>(Tag::RowsPerStrip)
            .ok()
            .flatten()
            .unwrap_or(spec.height)
            .max(1) as usize;
        let strips_per_plane = h.div_ceil(rows_per_strip);
        if offsets.len() != counts.len() || offsets.len() != strips_per_plane * planes {
            return None;
        }
        let row_bytes_plane = w * samples_per_plane * bytes_per_sample;
        for plane in 0..planes {
            for s_idx in 0..strips_per_plane {
                let idx = plane * strips_per_plane + s_idx;
                let off = offsets[idx] as usize;
                let len = counts[idx] as usize;
                let compressed = file_bytes.get(off..off.checked_add(len)?)?;
                let row_start = s_idx * rows_per_strip;
                let strip_rows = (h - row_start).min(rows_per_strip);
                let expected = strip_rows * row_bytes_plane;
                let mut raw = decompress_tiff_chunk(compressed, spec.compression, expected)?;
                if raw.len() < expected {
                    return None;
                }
                for r in 0..strip_rows {
                    let row_slice = &mut raw[r * row_bytes_plane..(r + 1) * row_bytes_plane];
                    unpredict_and_store_row(
                        row_slice,
                        w,
                        spec.bps,
                        spec.byte_order,
                        spec.predictor,
                        samples_per_plane,
                        total_samples,
                        if spec.planar == 2 { plane } else { 0 },
                        row_start + r,
                        &mut interleaved,
                    );
                }
            }
        }
    } else {
        let tile_w = dec.find_tag_unsigned::<u32>(Tag::TileWidth).ok()?? as usize;
        let tile_h = dec.find_tag_unsigned::<u32>(Tag::TileLength).ok()?? as usize;
        let offsets = dec.find_tag_unsigned_vec::<u64>(Tag::TileOffsets).ok()??;
        let counts = dec
            .find_tag_unsigned_vec::<u64>(Tag::TileByteCounts)
            .ok()??;
        if tile_w == 0 || tile_h == 0 {
            return None;
        }
        let tiles_x = w.div_ceil(tile_w);
        let tiles_y = h.div_ceil(tile_h);
        if offsets.len() != counts.len() || offsets.len() != tiles_x * tiles_y * planes {
            return None;
        }
        let tile_row_bytes = tile_w * samples_per_plane * bytes_per_sample;
        let expected = tile_h * tile_row_bytes;
        for plane in 0..planes {
            for ty in 0..tiles_y {
                for tx in 0..tiles_x {
                    let idx = plane * (tiles_x * tiles_y) + ty * tiles_x + tx;
                    let off = offsets[idx] as usize;
                    let len = counts[idx] as usize;
                    let compressed = file_bytes.get(off..off.checked_add(len)?)?;
                    let mut raw = decompress_tiff_chunk(compressed, spec.compression, expected)?;
                    if raw.len() < expected {
                        return None;
                    }
                    let copy_w = (w - tx * tile_w).min(tile_w);
                    let copy_h = (h - ty * tile_h).min(tile_h);
                    for r in 0..copy_h {
                        let row_slice = &mut raw[r * tile_row_bytes..(r + 1) * tile_row_bytes];
                        unpredict_and_store_tile_row(
                            row_slice,
                            tile_w,
                            copy_w,
                            spec.bps,
                            spec.byte_order,
                            spec.predictor,
                            samples_per_plane,
                            total_samples,
                            if spec.planar == 2 { plane } else { 0 },
                            tx * tile_w,
                            ty * tile_h + r,
                            w,
                            &mut interleaved,
                        );
                    }
                }
            }
        }
    }

    Some(split_tiff_samples(
        spec.width,
        spec.height,
        total_samples,
        &interleaved,
        spec.extra_samples,
        spec.irb_names,
    ))
}

fn decompress_tiff_chunk(data: &[u8], compression: u16, expected: usize) -> Option<Vec<u8>> {
    match compression {
        1 => Some(data.to_vec()),
        8 | 0x80B2 => {
            let mut out = Vec::with_capacity(expected);
            let mut decoder = ZlibDecoder::new(data);
            decoder.read_to_end(&mut out).ok()?;
            Some(out)
        }
        5 => {
            let mut dec = weezl::decode::Decoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8);
            dec.decode(data).ok()
        }
        32773 => decode_packbits(data, expected),
        _ => None,
    }
}

pub(crate) fn decode_packbits(src: &[u8], expected: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(expected);
    let mut i = 0usize;
    while i < src.len() && out.len() < expected {
        let header = src[i] as i8;
        i += 1;
        if header >= 0 {
            let count = (header as usize + 1).min(expected - out.len());
            let end = i.checked_add(header as usize + 1)?;
            let slice = src.get(i..end)?;
            out.extend_from_slice(&slice[..count]);
            i = end;
        } else if header != -128 {
            let count = ((1 - header as i32) as usize).min(expected - out.len());
            let val = *src.get(i)?;
            i += 1;
            out.resize(out.len() + count, val);
        }
    }
    Some(out)
}

#[allow(clippy::too_many_arguments)]
fn unpredict_and_store_row(
    row: &mut [u8],
    w: usize,
    bps: u8,
    byte_order: ByteOrder,
    predictor: u16,
    samples_per_plane: usize,
    total_samples: usize,
    plane_offset: usize,
    y: usize,
    out: &mut [u8],
) {
    unpredict_and_store_tile_row(
        row,
        w,
        w,
        bps,
        byte_order,
        predictor,
        samples_per_plane,
        total_samples,
        plane_offset,
        0,
        y,
        w,
        out,
    );
}

#[allow(clippy::too_many_arguments)]
fn unpredict_and_store_tile_row(
    row: &mut [u8],
    row_pixels: usize,
    copy_w: usize,
    bps: u8,
    byte_order: ByteOrder,
    predictor: u16,
    samples_per_plane: usize,
    total_samples: usize,
    plane_offset: usize,
    x_offset: usize,
    y: usize,
    img_w: usize,
    out: &mut [u8],
) {
    if bps == 8 {
        if predictor == 2 {
            for i in samples_per_plane..(row_pixels * samples_per_plane) {
                row[i] = row[i].wrapping_add(row[i - samples_per_plane]);
            }
        }
        for x in 0..copy_w {
            let dst_base = (y * img_w + (x_offset + x)) * total_samples + plane_offset;
            let src_base = x * samples_per_plane;
            for s in 0..samples_per_plane {
                out[dst_base + s] = row[src_base + s];
            }
        }
    } else if bps == 16 {
        let count = row_pixels * samples_per_plane;
        let mut vals = Vec::with_capacity(count);
        for chunk in row[..count * 2].chunks_exact(2) {
            let v = match byte_order {
                ByteOrder::LittleEndian => u16::from_le_bytes([chunk[0], chunk[1]]),
                ByteOrder::BigEndian => u16::from_be_bytes([chunk[0], chunk[1]]),
            };
            vals.push(v);
        }
        if predictor == 2 {
            for i in samples_per_plane..count {
                vals[i] = vals[i].wrapping_add(vals[i - samples_per_plane]);
            }
        }
        for x in 0..copy_w {
            let dst_base = (y * img_w + (x_offset + x)) * total_samples + plane_offset;
            let src_base = x * samples_per_plane;
            for s in 0..samples_per_plane {
                out[dst_base + s] = (vals[src_base + s] >> 8) as u8;
            }
        }
    }
}

fn tiff_rgb_channel_layout(
    total_samples: usize,
    extra_samples: &[u16],
    irb_names: &[String],
) -> (bool, Vec<String>) {
    // Decide whether sample index 3 is transparency Alpha or the first custom channel:
    // - Unspecified (0) at index 0 -> never transparency; all extra samples are custom channels.
    // - AssociatedAlpha (1) at index 0 -> transparency alpha (premultiplied), remaining extra samples are custom.
    // - UnassociatedAlpha (2) -> transparency alpha if more Unspecified samples follow ([2, 0, ...]),
    //   or standard RGBA, except legacy 4-sample Duckx TIFFs with 1 non-"Transparency" IRB name.
    // - Missing / other -> transparency alpha unless IRB names account for every extra sample.
    let first_extra = extra_samples.first().copied();
    let extra_count = total_samples.saturating_sub(3);
    let has_alpha_channel = match first_extra {
        Some(0) => false,
        Some(1) => true,
        Some(2) => {
            if extra_samples.len() > 1 && extra_samples[1] == 0 {
                true
            } else {
                !(total_samples == 4
                    && irb_names.len() == 1
                    && !irb_names[0].eq_ignore_ascii_case("Transparency"))
            }
        }
        _ => !(irb_names.len() == extra_count && !irb_names.is_empty()),
    };

    let custom_start = if has_alpha_channel { 4 } else { 3 };
    let custom_count = total_samples.saturating_sub(custom_start);
    let name_skip = usize::from(has_alpha_channel && irb_names.len() == custom_count + 1);
    let names = (0..custom_count)
        .map(|idx| {
            irb_names
                .get(name_skip + idx)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Alpha {}", idx + 1))
        })
        .collect();
    (has_alpha_channel, names)
}

fn split_tiff_samples(
    width: u32,
    height: u32,
    total_samples: usize,
    interleaved: &[u8],
    extra_samples: &[u16],
    irb_names: &[String],
) -> DecodedImage {
    let pixels = (width as usize) * (height as usize);
    let mut rgba = vec![0u8; pixels * 4];

    let (has_alpha_channel, extra_names) =
        tiff_rgb_channel_layout(total_samples, extra_samples, irb_names);
    let associated_alpha = has_alpha_channel && extra_samples.first().copied() == Some(1);
    let custom_start = if has_alpha_channel { 4 } else { 3 };
    let mut custom_bufs: Vec<Vec<u8>> = (0..extra_names.len())
        .map(|_| Vec::with_capacity(pixels))
        .collect();

    for i in 0..pixels {
        let src_o = i * total_samples;
        let dst_o = i * 4;
        let mut r = interleaved[src_o];
        let mut g = interleaved[src_o + 1];
        let mut b = interleaved[src_o + 2];
        let a = if has_alpha_channel {
            let alpha = interleaved[src_o + 3];
            if associated_alpha && alpha > 0 && alpha < 255 {
                let scale = 255.0 / alpha as f32;
                r = (r as f32 * scale).round().clamp(0.0, 255.0) as u8;
                g = (g as f32 * scale).round().clamp(0.0, 255.0) as u8;
                b = (b as f32 * scale).round().clamp(0.0, 255.0) as u8;
            }
            alpha
        } else {
            255
        };
        rgba[dst_o] = r;
        rgba[dst_o + 1] = g;
        rgba[dst_o + 2] = b;
        rgba[dst_o + 3] = a;
        for (c_idx, buf) in custom_bufs.iter_mut().enumerate() {
            buf.push(interleaved[src_o + custom_start + c_idx]);
        }
    }

    let extra_channels = custom_bufs
        .into_iter()
        .zip(extra_names)
        .map(|(data, name)| ExtraChannel {
            name,
            data: Arc::<[u8]>::from(data),
        })
        .collect();

    DecodedImage {
        width,
        height,
        rgba: Arc::<[u8]>::from(rgba),
        extra_channels,
    }
}

// ============================================================================
// Multi-channel OpenEXR Decoder
// ============================================================================

fn decode_exr_channel_map(bytes: &[u8]) -> Vec<(String, String)> {
    if bytes.len() < 4 {
        return Vec::new();
    }
    let count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let mut pos = 4usize;
    let mut out = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        if pos + 4 > bytes.len() {
            break;
        }
        let elen = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        pos += 4;
        if pos + elen + 4 > bytes.len() {
            break;
        }
        let exr_name = String::from_utf8_lossy(&bytes[pos..pos + elen]).into_owned();
        pos += elen;
        let dlen = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        pos += 4;
        if pos + dlen > bytes.len() {
            break;
        }
        let disp_name = String::from_utf8_lossy(&bytes[pos..pos + dlen]).into_owned();
        pos += dlen;
        out.push((exr_name, disp_name));
    }
    out
}

fn exr_samples_to_u8(samples: &exr::prelude::FlatSamples, len: usize) -> Vec<u8> {
    use exr::prelude::FlatSamples;
    let to_byte = |v: f32| -> u8 {
        if v.is_finite() {
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            0
        }
    };
    let mut out: Vec<u8> = match samples {
        FlatSamples::F16(v) => v.iter().map(|s| to_byte(s.to_f32())).collect(),
        FlatSamples::F32(v) => v.iter().map(|&s| to_byte(s)).collect(),
        FlatSamples::U32(v) => v
            .iter()
            .map(|&s| ((s as f64 / u32::MAX as f64) * 255.0).round() as u8)
            .collect(),
    };
    out.resize(len, 0);
    out
}

fn decode_exr(bytes: &[u8]) -> Result<DecodedImage, String> {
    use exr::prelude::*;

    let image = read()
        .no_deep_data()
        .largest_resolution_level()
        .all_channels()
        .first_valid_layer()
        .all_attributes()
        .from_buffered(Cursor::new(bytes))
        .map_err(|e| format!("EXR decode failed: {e}"))?;

    let layer = &image.layer_data;
    let width = layer.size.0 as u32;
    let height = layer.size.1 as u32;
    if width == 0 || height == 0 {
        return Err("EXR has zero dimensions".to_string());
    }
    let pixels = (width as usize) * (height as usize);

    let mut r: Option<Vec<u8>> = None;
    let mut g: Option<Vec<u8>> = None;
    let mut b: Option<Vec<u8>> = None;
    let mut a: Option<Vec<u8>> = None;
    let mut extras: Vec<(String, Vec<u8>)> = Vec::new();

    for ch in &layer.channel_data.list {
        let name = ch.name.to_string();
        let plane = exr_samples_to_u8(&ch.sample_data, pixels);
        match name.to_ascii_uppercase().as_str() {
            "R" => r = Some(plane),
            "G" => g = Some(plane),
            "B" => b = Some(plane),
            "A" => a = Some(plane),
            _ => extras.push((name, plane)),
        }
    }

    let r_buf = r.unwrap_or_else(|| vec![0u8; pixels]);
    let g_buf = g.unwrap_or_else(|| vec![0u8; pixels]);
    let b_buf = b.unwrap_or_else(|| vec![0u8; pixels]);
    let a_buf = a.unwrap_or_else(|| vec![255u8; pixels]);

    let mut rgba = Vec::with_capacity(pixels * 4);
    for i in 0..pixels {
        rgba.push(r_buf[i]);
        rgba.push(g_buf[i]);
        rgba.push(b_buf[i]);
        rgba.push(a_buf[i]);
    }

    let ordered_extras: Vec<ExtraChannel> = if let Some(AttributeValue::Custom {
        kind,
        bytes: map_bytes,
    }) = layer
        .attributes
        .other
        .get(&Text::new_or_panic(EXR_ATTR_CHANNEL_MAP))
        && kind.to_string() == EXR_ATTR_CUSTOM_KIND
    {
        let map = decode_exr_channel_map(map_bytes);
        let mut remaining = extras;
        let mut out = Vec::with_capacity(map.len() + remaining.len());
        for (exr_name, disp_name) in map {
            if let Some(pos) = remaining.iter().position(|(n, _)| n == &exr_name) {
                let (_, data) = remaining.remove(pos);
                out.push(ExtraChannel {
                    name: disp_name,
                    data: Arc::<[u8]>::from(data),
                });
            }
        }
        for (name, data) in remaining {
            out.push(ExtraChannel {
                name,
                data: Arc::<[u8]>::from(data),
            });
        }
        out
    } else {
        extras
            .into_iter()
            .map(|(name, data)| ExtraChannel {
                name,
                data: Arc::<[u8]>::from(data),
            })
            .collect()
    };

    Ok(DecodedImage {
        width,
        height,
        rgba: Arc::<[u8]>::from(rgba),
        extra_channels: ordered_extras,
    })
}

fn order_exr_extra_names(
    mut extras: Vec<String>,
    other_attrs: &std::collections::HashMap<exr::prelude::Text, exr::prelude::AttributeValue>,
) -> Vec<String> {
    use exr::prelude::{AttributeValue, Text};
    if let Some(AttributeValue::Custom {
        kind,
        bytes: map_bytes,
    }) = other_attrs.get(&Text::new_or_panic(EXR_ATTR_CHANNEL_MAP))
        && kind.to_string() == EXR_ATTR_CUSTOM_KIND
    {
        let map = decode_exr_channel_map(map_bytes);
        let mut out = Vec::with_capacity(map.len() + extras.len());
        for (exr_name, disp_name) in map {
            if let Some(pos) = extras.iter().position(|n| n == &exr_name) {
                extras.remove(pos);
                out.push(disp_name);
            }
        }
        out.extend(extras);
        out
    } else {
        extras
    }
}

// ============================================================================
// Header-only image metadata inspection (format, bit depth, channels)
// ============================================================================

/// Lightweight header-only metadata describing an image file's format and channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageMetadata {
    pub format: &'static str,
    pub dimensions: (u32, u32),
    pub base_channels: &'static str,
    pub base_channel_count: usize,
    pub has_alpha: bool,
    pub bits_per_channel: Option<u8>,
    pub is_float: bool,
    pub extra_channels: Vec<String>,
}

impl ImageMetadata {
    pub fn total_channels(&self) -> usize {
        self.base_channel_count + self.extra_channels.len()
    }

    pub fn format_label(&self) -> String {
        match (self.bits_per_channel, self.is_float) {
            (Some(bits), true) => format!("{} · {bits}-bit float", self.format),
            (Some(bits), false) => format!("{} · {bits}-bit", self.format),
            (None, _) => self.format.to_string(),
        }
    }

    pub fn channel_summary(&self) -> String {
        let total = self.total_channels();
        if self.extra_channels.is_empty() {
            if !self.base_channels.is_empty() {
                format!("{total} ch ({})", self.base_channels)
            } else {
                format!("{total} ch")
            }
        } else if !self.base_channels.is_empty() {
            format!("{total} ch ({} + {})", self.base_channels, self.extra_channels.len())
        } else {
            format!("{total} ch")
        }
    }

    pub fn channel_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = match self.base_channels {
            "RGB" => vec!["R".into(), "G".into(), "B".into()],
            "RGBA" => vec!["R".into(), "G".into(), "B".into(), "A".into()],
            "Gray" => vec!["Gray".into()],
            "Gray + A" => vec!["Gray".into(), "A".into()],
            "CMYK" => vec!["C".into(), "M".into(), "Y".into(), "K".into()],
            "CMYK + A" => vec!["C".into(), "M".into(), "Y".into(), "K".into(), "A".into()],
            "Indexed" => vec!["Indexed".into()],
            "" => Vec::new(),
            other => vec![other.into()],
        };
        labels.extend(self.extra_channels.iter().cloned());
        labels
    }
}

fn image_format_label(fmt: image::ImageFormat) -> &'static str {
    match fmt {
        image::ImageFormat::Png => "PNG",
        image::ImageFormat::Jpeg => "JPEG",
        image::ImageFormat::WebP => "WebP",
        image::ImageFormat::Gif => "GIF",
        image::ImageFormat::Bmp => "BMP",
        image::ImageFormat::Ico => "ICO",
        image::ImageFormat::Tiff => "TIFF",
        image::ImageFormat::OpenExr => "EXR",
        image::ImageFormat::Avif => "AVIF",
        image::ImageFormat::Hdr => "HDR",
        image::ImageFormat::Tga => "TGA",
        image::ImageFormat::Pnm => "PNM",
        image::ImageFormat::Qoi => "QOI",
        image::ImageFormat::Dds => "DDS",
        image::ImageFormat::Farbfeld => "Farbfeld",
        _ => "Image",
    }
}

fn inspect_tiff_reader<R: Read + std::io::Seek>(reader: R) -> Option<ImageMetadata> {
    let mut dec = TiffDecoder::new(reader).ok()?;
    let dimensions = dec.dimensions().ok()?;
    let photometric = dec
        .find_tag_unsigned::<u16>(Tag::PhotometricInterpretation)
        .ok()
        .flatten()
        .unwrap_or(1);
    let samples = dec
        .find_tag_unsigned::<u16>(Tag::SamplesPerPixel)
        .ok()
        .flatten()
        .unwrap_or(1) as usize;
    let extra_samples = dec
        .find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)
        .ok()
        .flatten()
        .unwrap_or_default();
    let bits_per_sample = dec
        .find_tag_unsigned_vec::<u16>(Tag::BitsPerSample)
        .ok()
        .flatten()
        .unwrap_or_else(|| vec![1]);
    let sample_formats = dec
        .find_tag_unsigned_vec::<u16>(Tag::SampleFormat)
        .ok()
        .flatten()
        .unwrap_or_else(|| vec![1]);
    let irb_names = match dec.find_tag(Tag::Unknown(TAG_PHOTOSHOP_IRB)) {
        Ok(Some(val)) => val
            .into_u8_vec()
            .map(|bytes| parse_photoshop_channel_irb(&bytes))
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let (base_channels, base_channel_count, has_alpha, extra_channels) = match photometric {
        2 => {
            let (has_alpha, extras) = tiff_rgb_channel_layout(samples, &extra_samples, &irb_names);
            if has_alpha {
                ("RGBA", 4, true, extras)
            } else {
                ("RGB", 3, false, extras)
            }
        }
        0 | 1 => {
            let first_extra = extra_samples.first().copied();
            let extra_count = samples.saturating_sub(1);
            let has_alpha = samples >= 2
                && match first_extra {
                    Some(0) => false,
                    Some(1 | 2) => true,
                    _ => !(irb_names.len() == extra_count && !irb_names.is_empty()),
                };
            let base_count = if has_alpha { 2 } else { 1 };
            let custom_count = samples.saturating_sub(base_count);
            let name_skip = usize::from(has_alpha && irb_names.len() == custom_count + 1);
            let extras = (0..custom_count)
                .map(|idx| {
                    irb_names
                        .get(name_skip + idx)
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("Alpha {}", idx + 1))
                })
                .collect();
            if has_alpha {
                ("Gray + A", 2, true, extras)
            } else {
                ("Gray", 1, false, extras)
            }
        }
        5 => {
            let has_alpha = samples > 4 && matches!(extra_samples.first().copied(), Some(1 | 2));
            let base_count = if has_alpha { 5 } else { 4 };
            let custom_count = samples.saturating_sub(base_count);
            let name_skip = usize::from(has_alpha && irb_names.len() == custom_count + 1);
            let extras = (0..custom_count)
                .map(|idx| {
                    irb_names
                        .get(name_skip + idx)
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("Alpha {}", idx + 1))
                })
                .collect();
            if has_alpha {
                ("CMYK + A", 5, true, extras)
            } else {
                ("CMYK", 4, false, extras)
            }
        }
        3 => ("Indexed", 1, false, Vec::new()),
        _ => {
            let has_alpha = !extra_samples.is_empty();
            ("", samples, has_alpha, Vec::new())
        }
    };

    let bits_per_channel = bits_per_sample
        .first()
        .copied()
        .and_then(|b| u8::try_from(b).ok());
    let is_float = sample_formats.first().copied() == Some(3);

    Some(ImageMetadata {
        format: "TIFF",
        dimensions,
        base_channels,
        base_channel_count,
        has_alpha,
        bits_per_channel,
        is_float,
        extra_channels,
    })
}

fn inspect_exr_reader<R: Read + std::io::Seek>(reader: R) -> Option<ImageMetadata> {
    use exr::meta::attribute::SampleType;
    let meta = exr::meta::MetaData::read_from_buffered(reader, false).ok()?;
    let header = meta.headers.first()?;
    let dimensions = (header.layer_size.0 as u32, header.layer_size.1 as u32);

    let mut has_r = false;
    let mut has_g = false;
    let mut has_b = false;
    let mut has_a = false;
    let mut has_y = false;
    let mut raw_extras = Vec::new();
    let mut alpha_name = None;

    for ch in &header.channels.list {
        let name = ch.name.to_string();
        match name.to_ascii_uppercase().as_str() {
            "R" => has_r = true,
            "G" => has_g = true,
            "B" => has_b = true,
            "A" => {
                has_a = true;
                alpha_name = Some(name);
            }
            "Y" => has_y = true,
            _ => raw_extras.push(name),
        }
    }

    let (base_channels, base_channel_count, has_alpha) = if has_r || has_g || has_b {
        if has_a {
            ("RGBA", 4, true)
        } else {
            ("RGB", 3, false)
        }
    } else if has_y {
        if has_a {
            ("Gray + A", 2, true)
        } else {
            ("Gray", 1, false)
        }
    } else {
        if let Some(a) = alpha_name {
            raw_extras.push(a);
        }
        ("", 0, false)
    };

    let extra_channels = order_exr_extra_names(raw_extras, &header.own_attributes.other);
    let (bits_per_channel, is_float) = match header.channels.list.first().map(|c| c.sample_type) {
        Some(SampleType::F16) => (Some(16), true),
        Some(SampleType::F32) => (Some(32), true),
        Some(SampleType::U32) => (Some(32), false),
        None => (None, false),
    };

    Some(ImageMetadata {
        format: "EXR",
        dimensions,
        base_channels,
        base_channel_count,
        has_alpha,
        bits_per_channel,
        is_float,
        extra_channels,
    })
}

fn metadata_from_color_type(format: &'static str, dimensions: (u32, u32), color: image::ColorType) -> ImageMetadata {
    let (base_channels, base_channel_count, has_alpha, bits_per_channel, is_float) = match color {
        image::ColorType::L8 => ("Gray", 1, false, Some(8), false),
        image::ColorType::L16 => ("Gray", 1, false, Some(16), false),
        image::ColorType::La8 => ("Gray + A", 2, true, Some(8), false),
        image::ColorType::La16 => ("Gray + A", 2, true, Some(16), false),
        image::ColorType::Rgb8 => ("RGB", 3, false, Some(8), false),
        image::ColorType::Rgb16 => ("RGB", 3, false, Some(16), false),
        image::ColorType::Rgb32F => ("RGB", 3, false, Some(32), true),
        image::ColorType::Rgba8 => ("RGBA", 4, true, Some(8), false),
        image::ColorType::Rgba16 => ("RGBA", 4, true, Some(16), false),
        image::ColorType::Rgba32F => ("RGBA", 4, true, Some(32), true),
        _ => (
            "",
            color.channel_count() as usize,
            color.has_alpha(),
            Some((color.bits_per_pixel() / color.channel_count().max(1) as u16) as u8),
            false,
        ),
    };
    ImageMetadata {
        format,
        dimensions,
        base_channels,
        base_channel_count,
        has_alpha,
        bits_per_channel,
        is_float,
        extra_channels: Vec::new(),
    }
}

fn inspect_standard_reader<R: std::io::BufRead + std::io::Seek>(reader: R) -> Option<ImageMetadata> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(reader).with_guessed_format().ok()?;
    let format = reader.format()?;
    let decoder = reader.into_decoder().ok()?;
    Some(metadata_from_color_type(
        image_format_label(format),
        decoder.dimensions(),
        decoder.color_type(),
    ))
}

fn inspect_tga_reader<R: std::io::BufRead + std::io::Seek>(reader: R) -> Option<ImageMetadata> {
    use image::ImageDecoder;
    let decoder = image::codecs::tga::TgaDecoder::new(reader).ok()?;
    Some(metadata_from_color_type(
        "TGA",
        decoder.dimensions(),
        decoder.color_type(),
    ))
}

/// Inspects image format, dimensions, bit depth, and channels from headers only.
pub fn inspect_image_metadata(bytes: &[u8]) -> Option<ImageMetadata> {
    if is_tiff_bytes(bytes)
        && let Some(meta) = inspect_tiff_reader(Cursor::new(bytes))
    {
        return Some(meta);
    }
    if is_exr_bytes(bytes)
        && let Some(meta) = inspect_exr_reader(Cursor::new(bytes))
    {
        return Some(meta);
    }
    if duckx_core::is_psd_bytes(bytes)
        && let Some(meta) = crate::formats::psd::inspect_psd_bytes(bytes)
    {
        return Some(meta);
    }
    if duckx_core::is_sgi_bytes(bytes)
        && let Some(meta) = crate::formats::sgi::inspect_sgi_bytes(bytes)
    {
        return Some(meta);
    }
    if duckx_core::is_dpx_bytes(bytes)
        && let Some(meta) = crate::formats::dpx::inspect_dpx_bytes(bytes)
    {
        return Some(meta);
    }
    if duckx_core::is_cineon_bytes(bytes)
        && let Some(meta) = crate::formats::dpx::inspect_cineon_bytes(bytes)
    {
        return Some(meta);
    }
    if duckx_core::is_pfm_bytes(bytes)
        && let Some(meta) = crate::formats::pfm::inspect_pfm_bytes(bytes)
    {
        return Some(meta);
    }
    if duckx_core::is_dds_bytes(bytes)
        && let Some(meta) = crate::formats::dds::inspect_dds_bytes(bytes)
    {
        return Some(meta);
    }
    if let Some(meta) = inspect_standard_reader(Cursor::new(bytes)) {
        return Some(meta);
    }
    if duckx_core::is_tga_bytes(bytes) {
        return inspect_tga_reader(Cursor::new(bytes));
    }
    None
}

/// Inspects image format, dimensions, bit depth, and channels from a file path
/// using buffered header reads without loading pixel data into memory.
pub fn inspect_image_metadata_from_path(path: &std::path::Path) -> Option<ImageMetadata> {
    use std::io::{BufReader, Seek};
    let mut file = std::fs::File::open(path).ok()?;
    let mut header = [0u8; 2048];
    let read_len = file.read(&mut header).ok()?;
    let header = &header[..read_len];
    file.seek(std::io::SeekFrom::Start(0)).ok()?;

    if is_tiff_bytes(header) {
        return inspect_tiff_reader(BufReader::new(file));
    }
    if is_exr_bytes(header) {
        return inspect_exr_reader(BufReader::new(file));
    }
    if duckx_core::is_psd_bytes(header) {
        return crate::formats::psd::inspect_psd_bytes(header);
    }
    if duckx_core::is_sgi_bytes(header) {
        return crate::formats::sgi::inspect_sgi_bytes(header);
    }
    if duckx_core::is_dpx_bytes(header) {
        return crate::formats::dpx::inspect_dpx_bytes(header);
    }
    if duckx_core::is_cineon_bytes(header) {
        return crate::formats::dpx::inspect_cineon_bytes(header);
    }
    if duckx_core::is_pfm_bytes(header) {
        return crate::formats::pfm::inspect_pfm_bytes(header);
    }
    if duckx_core::is_dds_bytes(header) {
        return crate::formats::dds::inspect_dds_bytes(header);
    }
    if let Some(meta) = inspect_standard_reader(BufReader::new(file)) {
        return Some(meta);
    }
    let is_tga_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tga"));
    if is_tga_ext || duckx_core::is_tga_bytes(header) {
        let file = std::fs::File::open(path).ok()?;
        return inspect_tga_reader(BufReader::new(file));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_export::tiff::build_photoshop_channel_irb;
    use crate::image_export::{encode_exr, encode_tiff};

    fn collect_irb_blocks(data: &[u8]) -> Vec<(u16, Vec<u8>)> {
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos + 12 <= data.len() {
            if &data[pos..pos + 4] != IRB_SIGNATURE {
                break;
            }
            let id = u16::from_be_bytes([data[pos + 4], data[pos + 5]]);
            pos += 6;
            let name_len = data[pos] as usize;
            pos += 1;
            let padded_name = if (1 + name_len) % 2 == 0 {
                name_len
            } else {
                name_len + 1
            };
            pos += padded_name;
            let size = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
                as usize;
            pos += 4;
            out.push((id, data[pos..pos + size].to_vec()));
            pos += size;
            if size % 2 == 1 && pos < data.len() {
                pos += 1;
            }
        }
        out
    }

    #[test]
    fn photoshop_irb_roundtrips_ascii_unicode_display_info_and_identifiers() {
        let names = ["Alpha 1", "Roughness", "AO_Mask", "ความเงา"];
        let irb = build_photoshop_channel_irb(&names, false);
        let parsed = parse_photoshop_channel_irb(&irb);
        assert_eq!(parsed, names);

        let blocks = collect_irb_blocks(&irb);
        let find = |id: u16| -> &[u8] {
            &blocks
                .iter()
                .find(|(bid, _)| *bid == id)
                .expect("missing IRB block")
                .1
        };
        assert_eq!(
            parse_pascal_channel_names(find(IRB_ALPHA_NAMES_ASCII)),
            ["Alpha 1", "Roughness", "AO_Mask", "???????"]
        );
        assert_eq!(
            parse_unicode_channel_names(find(IRB_ALPHA_NAMES_UNICODE)),
            names
        );
        let di = find(IRB_DISPLAY_INFO);
        assert_eq!(di.len(), 4 + 4 * 13);
        assert_eq!(&di[..4], &1u32.to_be_bytes());
        assert_eq!(u16::from_be_bytes([di[4 + 10], di[4 + 11]]), 50);
        assert_eq!(di[4 + 12], 1);
        let ids: Vec<u32> = find(IRB_ALPHA_IDENTIFIERS)
            .chunks_exact(4)
            .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        assert_eq!(ids, [3, 4, 5, 6]);

        let irb_tr = build_photoshop_channel_irb(&["Metallic"], true);
        let tr_blocks = collect_irb_blocks(&irb_tr);
        let find_tr = |id: u16| -> &[u8] {
            &tr_blocks
                .iter()
                .find(|(bid, _)| *bid == id)
                .expect("missing IRB block")
                .1
        };
        assert_eq!(
            parse_unicode_channel_names(find_tr(IRB_ALPHA_NAMES_UNICODE)),
            ["Transparency", "Metallic"]
        );
        let di_tr = find_tr(IRB_DISPLAY_INFO);
        assert_eq!(di_tr.len(), 4 + 2 * 13);
        assert_eq!(u16::from_be_bytes([di_tr[4 + 10], di_tr[4 + 11]]), 100);
        let ids_tr: Vec<u32> = find_tr(IRB_ALPHA_IDENTIFIERS)
            .chunks_exact(4)
            .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        assert_eq!(ids_tr, [0, 3]);
    }

    #[test]
    fn tiff_roundtrips_rgb_plus_custom_channels_without_alpha() {
        let img = DecodedImage {
            width: 2,
            height: 2,
            rgba: Arc::from([
                10, 20, 30, 255, //
                40, 50, 60, 255, //
                70, 80, 90, 255, //
                100, 110, 120, 255,
            ]),
            extra_channels: vec![
                ExtraChannel {
                    name: "Alpha 1".to_string(),
                    data: Arc::from([11, 22, 33, 44]),
                },
                ExtraChannel {
                    name: "Roughness".to_string(),
                    data: Arc::from([200, 150, 100, 50]),
                },
            ],
        };
        let tiff_bytes = encode_tiff(&img).expect("encode tiff");
        assert!(is_tiff_bytes(&tiff_bytes));
        assert_eq!(image_dimensions_from_bytes(&tiff_bytes), Some((2, 2)));

        let mut dec = TiffDecoder::new(Cursor::new(&tiff_bytes)).expect("open tiff");
        assert_eq!(
            dec.find_tag_unsigned::<u16>(Tag::SamplesPerPixel).unwrap(),
            Some(5)
        );
        assert_eq!(
            dec.find_tag_unsigned_vec::<u16>(Tag::BitsPerSample)
                .unwrap(),
            Some(vec![8, 8, 8, 8, 8])
        );
        assert_eq!(
            dec.find_tag_unsigned::<u16>(Tag::PlanarConfiguration)
                .unwrap(),
            Some(1)
        );
        assert_eq!(
            dec.find_tag_unsigned::<u16>(Tag::Predictor).unwrap(),
            Some(2)
        );
        assert_eq!(
            dec.find_tag_unsigned_vec::<u16>(Tag::ExtraSamples).unwrap(),
            Some(vec![0, 0])
        );
        let irb_bytes = dec
            .find_tag(Tag::Unknown(TAG_PHOTOSHOP_IRB))
            .unwrap()
            .expect("photoshop IRB tag")
            .into_u8_vec()
            .unwrap();
        assert_eq!(
            parse_photoshop_channel_irb(&irb_bytes),
            ["Alpha 1", "Roughness"]
        );
        let blocks = collect_irb_blocks(&irb_bytes);
        assert!(blocks.iter().any(|(id, _)| *id == IRB_DISPLAY_INFO));
        assert!(blocks.iter().any(|(id, _)| *id == IRB_ALPHA_IDENTIFIERS));

        let decoded = decode_image_bytes(&tiff_bytes).expect("decode tiff");
        assert_eq!(decoded, img);
    }

    #[test]
    fn tiff_roundtrips_transparent_rgba_plus_custom_channel() {
        let img = DecodedImage {
            width: 2,
            height: 1,
            rgba: Arc::from([200, 100, 40, 255, 200, 100, 50, 128]),
            extra_channels: vec![ExtraChannel {
                name: "Metallic".to_string(),
                data: Arc::from([77, 233]),
            }],
        };
        let tiff_bytes = encode_tiff(&img).expect("encode tiff");

        let mut dec = TiffDecoder::new(Cursor::new(&tiff_bytes)).expect("open tiff");
        assert_eq!(
            dec.find_tag_unsigned::<u16>(Tag::SamplesPerPixel).unwrap(),
            Some(5)
        );
        assert_eq!(
            dec.find_tag_unsigned_vec::<u16>(Tag::BitsPerSample)
                .unwrap(),
            Some(vec![8, 8, 8, 8, 8])
        );
        assert_eq!(
            dec.find_tag_unsigned::<u16>(Tag::PlanarConfiguration)
                .unwrap(),
            Some(1)
        );
        assert_eq!(
            dec.find_tag_unsigned::<u16>(Tag::Predictor).unwrap(),
            Some(2)
        );
        assert_eq!(
            dec.find_tag_unsigned_vec::<u16>(Tag::ExtraSamples).unwrap(),
            Some(vec![2, 0])
        );
        let irb_bytes = dec
            .find_tag(Tag::Unknown(TAG_PHOTOSHOP_IRB))
            .unwrap()
            .expect("photoshop IRB tag")
            .into_u8_vec()
            .unwrap();
        assert_eq!(
            parse_photoshop_channel_irb(&irb_bytes),
            ["Transparency", "Metallic"]
        );
        let blocks = collect_irb_blocks(&irb_bytes);
        let di = &blocks
            .iter()
            .find(|(id, _)| *id == IRB_DISPLAY_INFO)
            .unwrap()
            .1;
        assert_eq!(di.len(), 4 + 2 * 13);
        let ids: Vec<u32> = blocks
            .iter()
            .find(|(id, _)| *id == IRB_ALPHA_IDENTIFIERS)
            .unwrap()
            .1
            .chunks_exact(4)
            .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        assert_eq!(ids, [0, 3]);

        let decoded = decode_image_bytes(&tiff_bytes).expect("decode tiff");
        assert_eq!(decoded, img);
    }

    #[test]
    fn tiff_multi_strip_horizontal_predictor_roundtrips_bit_exact() {
        // Large enough (~800x400 * 4 samples = 1.28 MB > 1 MB strip threshold) to span multiple strips.
        let w = 800u32;
        let h = 400u32;
        let n = (w as usize) * (h as usize);
        let mut rgba = Vec::with_capacity(n * 4);
        let mut ch0 = Vec::with_capacity(n);
        for y in 0..h as usize {
            for x in 0..w as usize {
                rgba.push((x % 251) as u8);
                rgba.push((y % 251) as u8);
                rgba.push(((x ^ y) % 251) as u8);
                rgba.push(255);
                ch0.push(((x * 3 + y * 17) % 251) as u8);
            }
        }
        let img = DecodedImage {
            width: w,
            height: h,
            rgba: Arc::from(rgba),
            extra_channels: vec![ExtraChannel {
                name: "Alpha 1".to_string(),
                data: Arc::from(ch0),
            }],
        };
        let bytes = encode_tiff(&img).expect("encode multi-strip tiff");
        let mut dec = TiffDecoder::new(Cursor::new(&bytes)).expect("open tiff");
        let offsets = dec
            .find_tag_unsigned_vec::<u64>(Tag::StripOffsets)
            .unwrap()
            .unwrap();
        assert!(offsets.len() > 1, "expected multiple strips");

        let decoded = decode_image_bytes(&bytes).expect("decode multi-strip tiff");
        assert_eq!(decoded, img);
    }

    #[test]
    fn tiff_single_custom_channel_uses_unspecified_extra_sample_and_decodes_without_irb() {
        let img = DecodedImage {
            width: 2,
            height: 1,
            rgba: Arc::from([15, 25, 35, 255, 45, 55, 65, 255]),
            extra_channels: vec![ExtraChannel {
                name: "Alpha 1".to_string(),
                data: Arc::from([111, 222]),
            }],
        };
        let tiff_bytes = encode_tiff(&img).expect("encode tiff");

        let mut dec = TiffDecoder::new(Cursor::new(&tiff_bytes)).expect("open tiff");
        assert_eq!(
            dec.find_tag_unsigned::<u16>(Tag::SamplesPerPixel).unwrap(),
            Some(4)
        );
        assert_eq!(
            dec.find_tag_unsigned_vec::<u16>(Tag::ExtraSamples).unwrap(),
            Some(vec![0])
        );

        let decoded = decode_image_bytes(&tiff_bytes).expect("decode tiff");
        assert_eq!(decoded, img);

        // External TIFF with ExtraSamples = [0, 0] and no Photoshop IRB stays opaque RGBA + 2 custom channels.
        let raw_two_extra = [10, 20, 30, 77, 180];
        let no_irb = split_tiff_samples(1, 1, 5, &raw_two_extra, &[0, 0], &[]);
        assert_eq!(&no_irb.rgba[..], &[10, 20, 30, 255]);
        assert_eq!(no_irb.extra_channels.len(), 2);
        assert_eq!(no_irb.extra_channels[0].name, "Alpha 1");
        assert_eq!(&no_irb.extra_channels[0].data[..], &[77]);
        assert_eq!(no_irb.extra_channels[1].name, "Alpha 2");
        assert_eq!(&no_irb.extra_channels[1].data[..], &[180]);

        // Backward compatibility: earlier Duckx TIFFs tagged ExtraSamples = [2] with matching IRB name.
        let raw_legacy = [10, 20, 30, 99];
        let legacy = split_tiff_samples(1, 1, 4, &raw_legacy, &[2], &["Alpha 1".to_string()]);
        assert_eq!(&legacy.rgba[..], &[10, 20, 30, 255]);
        assert_eq!(legacy.extra_channels.len(), 1);
        assert_eq!(legacy.extra_channels[0].name, "Alpha 1");
        assert_eq!(&legacy.extra_channels[0].data[..], &[99]);
    }

    #[test]
    fn tiff_roundtrips_plain_rgba_without_extra_channels() {
        let img = DecodedImage::new_rgba(2, 1, Arc::from([12, 34, 56, 255, 78, 90, 112, 180]));
        let tiff_bytes = encode_tiff(&img).expect("encode plain tiff");
        let decoded = decode_image_bytes(&tiff_bytes).expect("decode plain tiff");
        assert_eq!(decoded, img);
    }

    #[test]
    fn exr_roundtrips_rgba_and_preserves_custom_channel_order_and_names() {
        let img = DecodedImage {
            width: 2,
            height: 2,
            rgba: Arc::from([
                0, 64, 128, 255, //
                255, 192, 32, 128, //
                10, 20, 30, 255, //
                40, 50, 60, 0,
            ]),
            extra_channels: vec![
                ExtraChannel {
                    name: "Roughness".to_string(),
                    data: Arc::from([0, 64, 128, 255]),
                },
                ExtraChannel {
                    name: "Alpha 1".to_string(),
                    data: Arc::from([255, 200, 100, 12]),
                },
            ],
        };
        let exr_bytes = encode_exr(&img).expect("encode exr");
        assert!(is_exr_bytes(&exr_bytes));
        assert_eq!(image_dimensions_from_bytes(&exr_bytes), Some((2, 2)));

        let decoded = decode_image_bytes(&exr_bytes).expect("decode exr");
        assert_eq!(decoded, img);
    }

    #[test]
    fn inspect_image_metadata_reads_png_variants_and_jpeg() {
        fn encode_png_color(w: u32, h: u32, color: image::ColorType, data: &[u8]) -> Vec<u8> {
            use image::ImageEncoder;
            let mut out = Vec::new();
            image::codecs::png::PngEncoder::new(&mut out)
                .write_image(data, w, h, color.into())
                .expect("encode png");
            out
        }

        let rgb8 = encode_png_color(2, 3, image::ColorType::Rgb8, &[0; 2 * 3 * 3]);
        let meta = inspect_image_metadata(&rgb8).expect("rgb8 png");
        assert_eq!(meta.format, "PNG");
        assert_eq!(meta.dimensions, (2, 3));
        assert_eq!(meta.format_label(), "PNG · 8-bit");
        assert_eq!(meta.channel_summary(), "3 ch (RGB)");
        assert_eq!(meta.channel_labels(), vec!["R", "G", "B"]);

        let rgba8 = encode_png_color(4, 2, image::ColorType::Rgba8, &[255; 4 * 2 * 4]);
        let meta = inspect_image_metadata(&rgba8).expect("rgba8 png");
        assert_eq!(meta.format_label(), "PNG · 8-bit");
        assert_eq!(meta.channel_summary(), "4 ch (RGBA)");
        assert_eq!(meta.channel_labels(), vec!["R", "G", "B", "A"]);

        let l8 = encode_png_color(2, 2, image::ColorType::L8, &[128; 4]);
        let meta = inspect_image_metadata(&l8).expect("l8 png");
        assert_eq!(meta.channel_summary(), "1 ch (Gray)");
        assert_eq!(meta.channel_labels(), vec!["Gray"]);

        let la8 = encode_png_color(2, 2, image::ColorType::La8, &[128; 8]);
        let meta = inspect_image_metadata(&la8).expect("la8 png");
        assert_eq!(meta.channel_summary(), "2 ch (Gray + A)");
        assert_eq!(meta.channel_labels(), vec!["Gray", "A"]);

        let rgb16 = encode_png_color(2, 2, image::ColorType::Rgb16, &[0; 2 * 2 * 3 * 2]);
        let meta = inspect_image_metadata(&rgb16).expect("rgb16 png");
        assert_eq!(meta.format_label(), "PNG · 16-bit");
        assert_eq!(meta.channel_summary(), "3 ch (RGB)");

        let mut jpg = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::new(3, 2))
            .write_to(&mut jpg, image::ImageFormat::Jpeg)
            .expect("encode jpeg");
        let meta = inspect_image_metadata(&jpg.into_inner()).expect("jpeg");
        assert_eq!(meta.format_label(), "JPEG · 8-bit");
        assert_eq!(meta.dimensions, (3, 2));
        assert_eq!(meta.channel_summary(), "3 ch (RGB)");
    }

    #[test]
    fn inspect_image_metadata_reads_multichannel_tiff_and_exr_and_path() {
        let opaque_tiff_img = DecodedImage {
            width: 2,
            height: 2,
            rgba: Arc::from([10, 20, 30, 255].repeat(4)),
            extra_channels: vec![
                ExtraChannel {
                    name: "Roughness".to_string(),
                    data: Arc::from([100u8; 4]),
                },
                ExtraChannel {
                    name: "Metallic".to_string(),
                    data: Arc::from([200u8; 4]),
                },
            ],
        };
        let opaque_tiff = encode_tiff(&opaque_tiff_img).expect("opaque tiff");
        let meta = inspect_image_metadata(&opaque_tiff).expect("inspect opaque tiff");
        assert_eq!(meta.format_label(), "TIFF · 8-bit");
        assert_eq!(meta.dimensions, (2, 2));
        assert_eq!(meta.channel_summary(), "5 ch (RGB + 2)");
        assert_eq!(
            meta.channel_labels(),
            vec!["R", "G", "B", "Roughness", "Metallic"]
        );

        let trans_tiff_img = DecodedImage {
            width: 2,
            height: 2,
            rgba: Arc::from([10, 20, 30, 128].repeat(4)),
            extra_channels: vec![ExtraChannel {
                name: "AO".to_string(),
                data: Arc::from([50u8; 4]),
            }],
        };
        let trans_tiff = encode_tiff(&trans_tiff_img).expect("transparent tiff");
        let meta = inspect_image_metadata(&trans_tiff).expect("inspect trans tiff");
        assert_eq!(meta.format_label(), "TIFF · 8-bit");
        assert_eq!(meta.channel_summary(), "5 ch (RGBA + 1)");
        assert_eq!(meta.channel_labels(), vec!["R", "G", "B", "A", "AO"]);

        let exr_bytes = encode_exr(&trans_tiff_img).expect("exr");
        let meta = inspect_image_metadata(&exr_bytes).expect("inspect exr");
        assert_eq!(meta.format_label(), "EXR · 16-bit float");
        assert_eq!(meta.dimensions, (2, 2));
        assert_eq!(meta.channel_summary(), "5 ch (RGBA + 1)");
        assert_eq!(meta.channel_labels(), vec!["R", "G", "B", "A", "AO"]);

        let tmp_path = std::env::temp_dir().join(format!(
            "duckx_meta_test_{}_{}.tif",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&tmp_path, &opaque_tiff).expect("write temp tiff");
        let from_path = inspect_image_metadata_from_path(&tmp_path).expect("inspect from path");
        let _ = std::fs::remove_file(&tmp_path);
        assert_eq!(from_path.format_label(), "TIFF · 8-bit");
        assert_eq!(from_path.channel_summary(), "5 ch (RGB + 2)");
        assert_eq!(
            from_path.channel_labels(),
            vec!["R", "G", "B", "Roughness", "Metallic"]
        );
    }
}
