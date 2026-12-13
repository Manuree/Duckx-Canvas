//! Pure headless image flip and crop operations shared by Desktop UI and `duckx-cli`.
//!
//! Preserves extra grayscale channels on multi-channel TIFFs and writes standard
//! PNGs for normal RGBA images.

use std::sync::Arc;

use image::imageops;

use crate::decode::{DecodedImage, ExtraChannel};
use crate::image_export::encode_tiff;
use crate::multichannel::decode_image_bytes;
use crate::rasterize::RasterFormat;

/// Axis for [`flip_image_bytes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipAxis {
    Horizontal,
    Vertical,
}

fn flip_or_crop_output(
    image: image::RgbaImage,
    extra_channels: Vec<ExtraChannel>,
) -> Result<Vec<u8>, String> {
    let w = image.width();
    let h = image.height();
    if extra_channels.is_empty() {
        return RasterFormat::Png.encode_rgba(w, h, image.as_raw());
    }
    let out = DecodedImage {
        width: w,
        height: h,
        rgba: Arc::<[u8]>::from(image.into_raw()),
        extra_channels,
    };
    encode_tiff(&out)
}

/// Flips an encoded image horizontally or vertically, preserving any multi-channel TIFF planes.
pub fn flip_image_bytes(
    bytes: &[u8],
    decoded: Option<&DecodedImage>,
    axis: FlipAxis,
) -> Result<Vec<u8>, String> {
    let owned_decoded;
    let decoded_ref = match decoded {
        Some(d) => d,
        None => {
            owned_decoded = decode_image_bytes(bytes)?;
            &owned_decoded
        }
    };
    let mut image = image::RgbaImage::from_raw(
        decoded_ref.width,
        decoded_ref.height,
        decoded_ref.rgba.as_ref().to_vec(),
    )
    .ok_or_else(|| "Flip failed: invalid decoded pixel buffer".to_string())?;
    match axis {
        FlipAxis::Horizontal => imageops::flip_horizontal_in_place(&mut image),
        FlipAxis::Vertical => imageops::flip_vertical_in_place(&mut image),
    }

    let w = image.width();
    let h = image.height();
    let mut extra_channels = Vec::with_capacity(decoded_ref.extra_channels.len());
    for ch in &decoded_ref.extra_channels {
        let mut gray = image::GrayImage::from_raw(w, h, ch.data.to_vec())
            .ok_or_else(|| "Flip failed: invalid extra channel".to_string())?;
        match axis {
            FlipAxis::Horizontal => imageops::flip_horizontal_in_place(&mut gray),
            FlipAxis::Vertical => imageops::flip_vertical_in_place(&mut gray),
        }
        extra_channels.push(ExtraChannel {
            name: ch.name.clone(),
            data: Arc::<[u8]>::from(gray.into_raw()),
        });
    }
    flip_or_crop_output(image, extra_channels)
}

/// Crops an encoded image to half-open pixel bounds `(x1, y1, x2, y2)`,
/// preserving any multi-channel TIFF planes.
pub fn crop_image_bytes(
    bytes: &[u8],
    decoded: Option<&DecodedImage>,
    x1: u32,
    y1: u32,
    x2: u32,
    y2: u32,
) -> Result<Vec<u8>, String> {
    let owned_decoded;
    let decoded_ref = match decoded {
        Some(d) => d,
        None => {
            owned_decoded = decode_image_bytes(bytes)?;
            &owned_decoded
        }
    };
    let sw = decoded_ref.width;
    let sh = decoded_ref.height;
    if x1 >= x2 || y1 >= y2 || x2 > sw || y2 > sh {
        return Err(format!(
            "Crop failed: invalid rect ({x1},{y1},{x2},{y2}) for {sw}x{sh} image"
        ));
    }
    let image = image::RgbaImage::from_raw(sw, sh, decoded_ref.rgba.as_ref().to_vec())
        .ok_or_else(|| "Crop failed: invalid decoded pixel buffer".to_string())?;
    let cw = x2 - x1;
    let ch_h = y2 - y1;
    let cropped = imageops::crop_imm(&image, x1, y1, cw, ch_h).to_image();

    let mut extra_channels = Vec::with_capacity(decoded_ref.extra_channels.len());
    for ch in &decoded_ref.extra_channels {
        let mut plane = Vec::with_capacity((cw as usize) * (ch_h as usize));
        for row in y1..y2 {
            let start = (row as usize) * (sw as usize) + (x1 as usize);
            let end = start + (cw as usize);
            if end <= ch.data.len() {
                plane.extend_from_slice(&ch.data[start..end]);
            } else {
                plane.resize(plane.len() + (cw as usize), 0);
            }
        }
        extra_channels.push(ExtraChannel {
            name: ch.name.clone(),
            data: Arc::<[u8]>::from(plane),
        });
    }
    flip_or_crop_output(cropped, extra_channels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flip_and_crop_preserve_pixels_and_reject_invalid_bounds() {
        let rgba = [
            255, 0, 0, 255, // (0,0) red
            0, 255, 0, 255, // (1,0) green
            0, 0, 255, 255, // (0,1) blue
            255, 255, 0, 255, // (1,1) yellow
        ];
        let png = RasterFormat::Png.encode_rgba(2, 2, &rgba).unwrap();

        let flipped_h = flip_image_bytes(&png, None, FlipAxis::Horizontal).unwrap();
        let img_h = image::load_from_memory(&flipped_h).unwrap().to_rgba8();
        assert_eq!(img_h.get_pixel(0, 0).0, [0, 255, 0, 255]);
        assert_eq!(img_h.get_pixel(1, 0).0, [255, 0, 0, 255]);

        let flipped_v = flip_image_bytes(&png, None, FlipAxis::Vertical).unwrap();
        let img_v = image::load_from_memory(&flipped_v).unwrap().to_rgba8();
        assert_eq!(img_v.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(img_v.get_pixel(0, 1).0, [255, 0, 0, 255]);

        let cropped = crop_image_bytes(&png, None, 1, 1, 2, 2).unwrap();
        let img_c = image::load_from_memory(&cropped).unwrap().to_rgba8();
        assert_eq!((img_c.width(), img_c.height()), (1, 1));
        assert_eq!(img_c.get_pixel(0, 0).0, [255, 255, 0, 255]);

        assert!(crop_image_bytes(&png, None, 1, 0, 1, 2).is_err());
        assert!(crop_image_bytes(&png, None, 0, 0, 3, 2).is_err());
    }

    #[test]
    fn flip_and_crop_preserve_multichannel_tiff_extra_channels() {
        let decoded = DecodedImage {
            width: 2,
            height: 2,
            rgba: Arc::from([
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
            ]),
            extra_channels: vec![ExtraChannel {
                name: "Alpha 1".to_string(),
                data: Arc::from([11, 22, 33, 44]),
            }],
        };
        let flipped = flip_image_bytes(&[], Some(&decoded), FlipAxis::Horizontal).unwrap();
        let flipped_dec = decode_image_bytes(&flipped).unwrap();
        assert_eq!(flipped_dec.extra_channels.len(), 1);
        assert_eq!(flipped_dec.extra_channels[0].data.as_ref(), &[22, 11, 44, 33]);

        let cropped = crop_image_bytes(&[], Some(&decoded), 1, 0, 2, 2).unwrap();
        let cropped_dec = decode_image_bytes(&cropped).unwrap();
        assert_eq!((cropped_dec.width, cropped_dec.height), (1, 2));
        assert_eq!(cropped_dec.extra_channels[0].data.as_ref(), &[22, 44]);
    }
}
