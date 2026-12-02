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
use tiff::encoder::colortype::ColorType as TiffColorType;
use tiff::encoder::{Compression as TiffCompression, DeflateLevel, Predictor, TiffEncoder};
use tiff::tags::{ByteOrder, PhotometricInterpretation, SampleFormat, Tag};

use crate::decode::{DecodedImage, ExtraChannel};

const TAG_PHOTOSHOP_IRB: u16 = 34377;
const IRB_SIGNATURE: &[u8; 4] = b"8BIM";
const IRB_ALPHA_NAMES_ASCII: u16 = 0x03EE;
const IRB_ALPHA_NAMES_UNICODE: u16 = 0x0415;
const IRB_ALPHA_IDENTIFIERS: u16 = 0x041D;
const IRB_DISPLAY_INFO: u16 = 0x0435;
const MAX_TIFF_TOTAL_SAMPLES: usize = 20;

const EXR_ATTR_CHANNEL_MAP: &str = "duckx_extra_channels";
const EXR_ATTR_CUSTOM_KIND: &str = "duckx_ch_v1";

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
    if let Ok(reader) = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()
        && let Ok(dims) = reader.into_dimensions()
    {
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

/// Decodes any supported image format, preserving extra channels on TIFF and EXR files.
pub fn decode_image_bytes(bytes: &[u8]) -> Result<DecodedImage, String> {
    if is_tiff_bytes(bytes) {
        return decode_tiff(bytes);
    }
    if is_exr_bytes(bytes) {
        return decode_exr(bytes);
    }
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let rgba_img = img.to_rgba8();
    Ok(DecodedImage::new_rgba(
        rgba_img.width(),
        rgba_img.height(),
        Arc::<[u8]>::from(rgba_img.into_raw()),
    ))
}

fn validate_image_buffers(image: &DecodedImage) -> Result<(u32, u32, usize), String> {
    if image.width == 0 || image.height == 0 {
        return Err("Invalid zero image dimensions".to_string());
    }
    let pixels = (image.width as usize)
        .checked_mul(image.height as usize)
        .ok_or_else(|| "Image dimensions overflow".to_string())?;
    let expected_rgba = pixels
        .checked_mul(4)
        .ok_or_else(|| "Image buffer size overflow".to_string())?;
    if image.rgba.len() != expected_rgba {
        return Err("Invalid RGBA buffer length".to_string());
    }
    for ch in &image.extra_channels {
        if ch.data.len() != pixels {
            return Err(format!("Invalid extra channel '{}' buffer length", ch.name));
        }
    }
    Ok((image.width, image.height, pixels))
}

// ============================================================================
// Photoshop Image Resource Block (TIFF Tag 34377) for custom channel names
// ============================================================================

fn build_photoshop_channel_irb(names: &[&str], has_transparency: bool) -> Vec<u8> {
    let mut irb = Vec::new();
    let listed: Vec<&str> = has_transparency
        .then_some("Transparency")
        .into_iter()
        .chain(names.iter().copied())
        .collect();

    // 1. Resource 1006 (0x03EE): AlphaChannelsNames (concatenated Pascal strings).
    let mut pascal_payload = Vec::new();
    for &name in &listed {
        let mut bytes: Vec<u8> = name
            .chars()
            .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
            .take(255)
            .collect();
        if bytes.is_empty() {
            bytes.push(b' ');
        }
        pascal_payload.push(bytes.len() as u8);
        pascal_payload.extend_from_slice(&bytes);
    }
    write_irb_block(&mut irb, IRB_ALPHA_NAMES_ASCII, &pascal_payload);

    // 2. Resource 1045 (0x0415): UnicodeAlphaNames (4-byte BE UTF-16 code unit count + NUL-terminated UTF-16BE).
    let mut unicode_payload = Vec::new();
    for &name in &listed {
        let units: Vec<u16> = name.encode_utf16().collect();
        let count_with_nul = (units.len() + 1) as u32;
        unicode_payload.extend_from_slice(&count_with_nul.to_be_bytes());
        for u in units {
            unicode_payload.extend_from_slice(&u.to_be_bytes());
        }
        unicode_payload.extend_from_slice(&0u16.to_be_bytes());
    }
    write_irb_block(&mut irb, IRB_ALPHA_NAMES_UNICODE, &unicode_payload);

    // 3. Resource 1077 (0x0435): DisplayInfo v1 (4-byte version + 13-byte records per extra channel).
    let mut display_payload = Vec::with_capacity(4 + listed.len() * 13);
    display_payload.extend_from_slice(&1u32.to_be_bytes());
    if has_transparency {
        // Transparency record: RGB (0), red [65535, 0, 0, 0], opacity 100, kind 1 (masked).
        display_payload.extend_from_slice(&[0, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 100, 1]);
    }
    for _ in names {
        // Default Alpha channel record: RGB (0), red [65535, 0, 0, 0], opacity 50, kind 1 (masked).
        display_payload.extend_from_slice(&[0, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 50, 1]);
    }
    write_irb_block(&mut irb, IRB_DISPLAY_INFO, &display_payload);

    // 4. Resource 1053 (0x041D): AlphaIdentifiers (concatenated big-endian u32s, no count prefix).
    let mut ids_payload = Vec::with_capacity(listed.len() * 4);
    if has_transparency {
        ids_payload.extend_from_slice(&0u32.to_be_bytes());
    }
    for idx in 0..names.len() {
        ids_payload.extend_from_slice(&(3 + idx as u32).to_be_bytes());
    }
    write_irb_block(&mut irb, IRB_ALPHA_IDENTIFIERS, &ids_payload);

    irb
}

fn write_irb_block(out: &mut Vec<u8>, resource_id: u16, data: &[u8]) {
    out.extend_from_slice(IRB_SIGNATURE);
    out.extend_from_slice(&resource_id.to_be_bytes());
    // Empty Pascal name: 2 bytes [0, 0] to stay even-aligned.
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

fn parse_photoshop_channel_irb(data: &[u8]) -> Vec<String> {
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
        let size = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
            as usize;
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
// Multi-channel TIFF Encoder & Decoder
// ============================================================================

struct RgbSamples<const N: usize>;

impl<const N: usize> TiffColorType for RgbSamples<N> {
    type Inner = u8;
    const TIFF_VALUE: PhotometricInterpretation = PhotometricInterpretation::RGB;
    const BITS_PER_SAMPLE: &'static [u16] = &[8; N];
    const SAMPLE_FORMAT: &'static [SampleFormat] = &[SampleFormat::Uint; N];

    fn horizontal_predict(row: &[Self::Inner], result: &mut Vec<Self::Inner>) {
        let n = N.min(row.len());
        result.extend_from_slice(&row[..n]);
        result.extend(
            row.iter()
                .zip(&row[n..])
                .map(|(prev, current)| current.wrapping_sub(*prev)),
        );
    }
}

fn write_rgb_tiff_samples<const N: usize>(
    encoder: &mut TiffEncoder<&mut Cursor<Vec<u8>>>,
    w: u32,
    h: u32,
    data: &[u8],
    extra_samples: &[u16],
    irb: Option<&[u8]>,
) -> Result<(), String> {
    let mut img = encoder
        .new_image::<RgbSamples<N>>(w, h)
        .map_err(|e| format!("TIFF image setup failed: {e}"))?;
    let dir = img.encoder();
    dir.write_tag(Tag::PlanarConfiguration, 1u16)
        .map_err(|e| format!("TIFF PlanarConfiguration write failed: {e}"))?;
    if !extra_samples.is_empty() {
        dir.write_tag(Tag::ExtraSamples, extra_samples)
            .map_err(|e| format!("TIFF ExtraSamples write failed: {e}"))?;
    }
    if let Some(irb) = irb {
        dir.write_tag(Tag::Unknown(TAG_PHOTOSHOP_IRB), irb)
            .map_err(|e| format!("TIFF IRB tag write failed: {e}"))?;
    }
    img.write_data(data)
        .map_err(|e| format!("TIFF write failed: {e}"))
}

/// Encodes `image` as a multi-channel Deflate-compressed TIFF with horizontal predictor.
///
/// Custom channels are tagged with `ExtraSamples::Unspecified (0)` alongside Photoshop Tag
/// `34377` resources (`1006`, `1045`, `1077`, `1053`) so editors like Photoshop open them as
/// separate named channels instead of merging them into transparency.
pub fn encode_tiff(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let (w, h, pixels) = validate_image_buffers(image)?;
    let has_transparency = image.rgba.chunks_exact(4).any(|px| px[3] < 255);
    let extra_count = image.extra_channels.len();
    let total_samples = 3 + usize::from(has_transparency) + extra_count;
    if total_samples > MAX_TIFF_TOTAL_SAMPLES {
        return Err(format!(
            "TIFF supports at most {MAX_TIFF_TOTAL_SAMPLES} total samples per pixel (got {total_samples})"
        ));
    }

    let mut extra_tags = Vec::with_capacity(usize::from(has_transparency) + extra_count);
    if has_transparency {
        extra_tags.push(2u16);
    }
    extra_tags.resize(extra_tags.len() + extra_count, 0u16);

    let irb = if extra_count > 0 {
        let names: Vec<&str> = image
            .extra_channels
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        Some(build_photoshop_channel_irb(&names, has_transparency))
    } else {
        None
    };

    let data: Vec<u8> = if extra_count == 0 {
        if has_transparency {
            image.rgba.to_vec()
        } else {
            let mut rgb = Vec::with_capacity(pixels * 3);
            for px in image.rgba.chunks_exact(4) {
                rgb.extend_from_slice(&px[0..3]);
            }
            rgb
        }
    } else if !has_transparency {
        let mut buf = Vec::with_capacity(pixels * total_samples);
        for i in 0..pixels {
            let o = i * 4;
            buf.extend_from_slice(&image.rgba[o..o + 3]);
            for ch in &image.extra_channels {
                buf.push(ch.data[i]);
            }
        }
        buf
    } else {
        let mut buf = Vec::with_capacity(pixels * total_samples);
        for i in 0..pixels {
            let o = i * 4;
            buf.extend_from_slice(&image.rgba[o..o + 4]);
            for ch in &image.extra_channels {
                buf.push(ch.data[i]);
            }
        }
        buf
    };

    let mut out = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut out)
        .map_err(|e| format!("TIFF encoder init failed: {e}"))?
        .with_compression(TiffCompression::Deflate(DeflateLevel::Balanced))
        .with_predictor(Predictor::Horizontal);

    let irb_ref = irb.as_deref();
    match total_samples {
        3 => write_rgb_tiff_samples::<3>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        4 => write_rgb_tiff_samples::<4>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        5 => write_rgb_tiff_samples::<5>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        6 => write_rgb_tiff_samples::<6>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        7 => write_rgb_tiff_samples::<7>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        8 => write_rgb_tiff_samples::<8>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        9 => write_rgb_tiff_samples::<9>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        10 => write_rgb_tiff_samples::<10>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        11 => write_rgb_tiff_samples::<11>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        12 => write_rgb_tiff_samples::<12>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        13 => write_rgb_tiff_samples::<13>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        14 => write_rgb_tiff_samples::<14>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        15 => write_rgb_tiff_samples::<15>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        16 => write_rgb_tiff_samples::<16>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        17 => write_rgb_tiff_samples::<17>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        18 => write_rgb_tiff_samples::<18>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        19 => write_rgb_tiff_samples::<19>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        20 => write_rgb_tiff_samples::<20>(&mut encoder, w, h, &data, &extra_tags, irb_ref)?,
        _ => unreachable!(),
    }

    Ok(out.into_inner())
}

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

    let fallback = image::load_from_memory(bytes).map_err(|e| format!("TIFF decode failed: {e}"))?;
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
        let offsets = dec
            .find_tag_unsigned_vec::<u64>(Tag::StripOffsets)
            .ok()??;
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
        let offsets = dec
            .find_tag_unsigned_vec::<u64>(Tag::TileOffsets)
            .ok()??;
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

fn decode_packbits(src: &[u8], expected: usize) -> Option<Vec<u8>> {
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

    let associated_alpha = has_alpha_channel && first_extra == Some(1);
    let custom_start = if has_alpha_channel { 4 } else { 3 };
    let custom_count = total_samples.saturating_sub(custom_start);
    let name_skip = usize::from(has_alpha_channel && irb_names.len() == custom_count + 1);
    let mut custom_bufs: Vec<Vec<u8>> = (0..custom_count)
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
        .enumerate()
        .map(|(idx, data)| {
            let name = irb_names
                .get(name_skip + idx)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Alpha {}", idx + 1));
            ExtraChannel {
                name,
                data: Arc::<[u8]>::from(data),
            }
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
// Multi-channel OpenEXR Encoder & Decoder
// ============================================================================

fn sanitize_exr_channel_name(raw: &str, index: usize, used: &[String]) -> String {
    let mut base: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_control() && c != '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if base.is_empty()
        || matches!(
            base.to_ascii_uppercase().as_str(),
            "R" | "G" | "B" | "A"
        )
    {
        base = format!("Alpha {}", index + 1);
    }
    let mut candidate = base.clone();
    let mut suffix = 2usize;
    while used.iter().any(|u| u.eq_ignore_ascii_case(&candidate))
        || matches!(
            candidate.to_ascii_uppercase().as_str(),
            "R" | "G" | "B" | "A"
        )
    {
        candidate = format!("{base}_{suffix}");
        suffix += 1;
    }
    candidate
}

fn encode_exr_channel_map(pairs: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(pairs.len() as u32).to_le_bytes());
    for (exr_name, display_name) in pairs {
        let eb = exr_name.as_bytes();
        let db = display_name.as_bytes();
        out.extend_from_slice(&(eb.len() as u32).to_le_bytes());
        out.extend_from_slice(eb);
        out.extend_from_slice(&(db.len() as u32).to_le_bytes());
        out.extend_from_slice(db);
    }
    out
}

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
        let elen =
            u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                as usize;
        pos += 4;
        if pos + elen + 4 > bytes.len() {
            break;
        }
        let exr_name = String::from_utf8_lossy(&bytes[pos..pos + elen]).into_owned();
        pos += elen;
        let dlen =
            u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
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

/// Encodes `image` as a lossless ZIP16 float16 OpenEXR containing RGBA plus all `extra_channels`.
pub fn encode_exr(image: &DecodedImage) -> Result<Vec<u8>, String> {
    use exr::prelude::*;

    let (w, h, pixels) = validate_image_buffers(image)?;
    let size = (w as usize, h as usize);

    let mut r_vals = Vec::with_capacity(pixels);
    let mut g_vals = Vec::with_capacity(pixels);
    let mut b_vals = Vec::with_capacity(pixels);
    let mut a_vals = Vec::with_capacity(pixels);
    for px in image.rgba.chunks_exact(4) {
        r_vals.push(f16::from_f32(px[0] as f32 / 255.0));
        g_vals.push(f16::from_f32(px[1] as f32 / 255.0));
        b_vals.push(f16::from_f32(px[2] as f32 / 255.0));
        a_vals.push(f16::from_f32(px[3] as f32 / 255.0));
    }

    let mut channels: SmallVec<[AnyChannel<FlatSamples>; 4]> = SmallVec::new();
    channels.push(AnyChannel::new("R", FlatSamples::F16(r_vals)));
    channels.push(AnyChannel::new("G", FlatSamples::F16(g_vals)));
    channels.push(AnyChannel::new("B", FlatSamples::F16(b_vals)));
    channels.push(AnyChannel::new("A", FlatSamples::F16(a_vals)));

    let mut used_exr_names = Vec::with_capacity(image.extra_channels.len());
    let mut name_map = Vec::with_capacity(image.extra_channels.len());
    for (idx, ch) in image.extra_channels.iter().enumerate() {
        let exr_name = sanitize_exr_channel_name(&ch.name, idx, &used_exr_names);
        used_exr_names.push(exr_name.clone());
        name_map.push((exr_name.clone(), ch.name.clone()));
        let samples: Vec<f16> = ch
            .data
            .iter()
            .map(|&v| f16::from_f32(v as f32 / 255.0))
            .collect();
        channels.push(AnyChannel::new(
            Text::new_or_panic(&exr_name),
            FlatSamples::F16(samples),
        ));
    }

    let mut layer_attributes = LayerAttributes::named("rgba");
    if !name_map.is_empty() {
        layer_attributes.other.insert(
            Text::new_or_panic(EXR_ATTR_CHANNEL_MAP),
            AttributeValue::Custom {
                kind: Text::new_or_panic(EXR_ATTR_CUSTOM_KIND),
                bytes: SmallVec::from(encode_exr_channel_map(&name_map)),
            },
        );
    }

    let layer = Layer::new(
        size,
        layer_attributes,
        Encoding::SMALL_FAST_LOSSLESS,
        AnyChannels::sort(channels),
    );
    let exr_image = Image::from_layer(layer);
    let mut out = Cursor::new(Vec::new());
    exr_image
        .write()
        .to_buffered(&mut out)
        .map_err(|e| format!("EXR encode failed: {e}"))?;
    Ok(out.into_inner())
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

#[cfg(test)]
mod tests {
    use super::*;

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
            let size =
                u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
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
            dec.find_tag_unsigned_vec::<u16>(Tag::BitsPerSample).unwrap(),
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
            dec.find_tag_unsigned_vec::<u16>(Tag::BitsPerSample).unwrap(),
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
        let img = DecodedImage::new_rgba(
            2,
            1,
            Arc::from([12, 34, 56, 255, 78, 90, 112, 180]),
        );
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
}
