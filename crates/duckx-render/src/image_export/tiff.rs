use std::io::Cursor;

use duckx_core::OutputImageFormat;
use tiff::encoder::colortype::ColorType as TiffColorType;
use tiff::encoder::{Compression as TiffCompression, DeflateLevel, Predictor, TiffEncoder};
use tiff::tags::{PhotometricInterpretation, SampleFormat, Tag};

use super::{FormatEncoder, ImageEncodeOptions, validate_image_buffers};
use crate::decode::DecodedImage;
use crate::multichannel::{
    IRB_ALPHA_IDENTIFIERS, IRB_ALPHA_NAMES_ASCII, IRB_ALPHA_NAMES_UNICODE, IRB_DISPLAY_INFO,
    IRB_SIGNATURE, MAX_TIFF_TOTAL_SAMPLES, TAG_PHOTOSHOP_IRB,
};

pub struct TiffFormatEncoder;

impl FormatEncoder for TiffFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::Tiff
    }

    fn encode(
        &self,
        image: &DecodedImage,
        _options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_tiff(image)
    }
}

pub(crate) fn build_photoshop_channel_irb(names: &[&str], has_transparency: bool) -> Vec<u8> {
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
    let has_transparency = image.rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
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
            for px in image.rgba.as_chunks::<4>().0 {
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
