use std::io::Cursor;

use duckx_core::OutputImageFormat;

use super::{FormatEncoder, ImageEncodeOptions, validate_image_buffers};
use crate::decode::DecodedImage;
use crate::multichannel::{EXR_ATTR_CHANNEL_MAP, EXR_ATTR_CUSTOM_KIND};

pub struct ExrFormatEncoder;

impl FormatEncoder for ExrFormatEncoder {
    fn format(&self) -> OutputImageFormat {
        OutputImageFormat::Exr
    }

    fn encode(
        &self,
        image: &DecodedImage,
        _options: &ImageEncodeOptions,
    ) -> Result<Vec<u8>, String> {
        encode_exr(image)
    }
}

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
    if base.is_empty() || matches!(base.to_ascii_uppercase().as_str(), "R" | "G" | "B" | "A") {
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

/// Encodes `image` as a lossless ZIP16 float16 OpenEXR containing RGBA plus all `extra_channels`.
pub fn encode_exr(image: &DecodedImage) -> Result<Vec<u8>, String> {
    use exr::prelude::*;

    let (w, h, pixels) = validate_image_buffers(image)?;
    let size = (w as usize, h as usize);

    let mut r_vals = Vec::with_capacity(pixels);
    let mut g_vals = Vec::with_capacity(pixels);
    let mut b_vals = Vec::with_capacity(pixels);
    let mut a_vals = Vec::with_capacity(pixels);
    for px in image.rgba.as_chunks::<4>().0 {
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
