//! CPU RGBA8 renderer. Rows run in strips of 64, and each strip checks `cancel` first.

use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::math::unit_to_u8;
use crate::{
    ExternalWarp, NoiseColorMode, NoiseDimension, NoiseError, NoiseRenderRequest, NoiseSample,
    NoiseSettings, eval_prepared,
};

const STRIP_ROWS: usize = 64;

pub(crate) fn render_rgba8(
    req: &NoiseRenderRequest<'_>,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, NoiseError> {
    let len = rgba_len(req.width, req.height)?;
    if let Some(warp) = req.warp.as_ref() {
        crate::warp::validate_warp(warp)?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let settings = req.settings.sanitized();
    let width = req.width as usize;
    let row_bytes = width * 4;
    let mut out = vec![0_u8; len];
    let saw_cancel = AtomicBool::new(false);
    let warp = req.warp;
    let z = match settings.dimension {
        NoiseDimension::D2 => 0.0,
        NoiseDimension::D3 { z } => z,
    };
    let dim3 = matches!(settings.dimension, NoiseDimension::D3 { .. });

    out.par_chunks_mut(row_bytes * STRIP_ROWS)
        .enumerate()
        .for_each(|(strip, dst)| {
            if cancel.load(Ordering::Relaxed) {
                saw_cancel.store(true, Ordering::Relaxed);
                return;
            }
            let rows = dst.len() / row_bytes;
            let y0 = strip * STRIP_ROWS;
            for row in 0..rows {
                let y = y0 + row;
                let v = (y as f32 + 0.5) / req.height as f32;
                for x in 0..width {
                    let u = (x as f32 + 0.5) / req.width as f32;
                    let sample = sample_uv(u, v, z, dim3, &settings, warp);
                    let px = colorize(&sample, &settings);
                    let i = row * row_bytes + x * 4;
                    dst[i..i + 4].copy_from_slice(&px);
                }
            }
        });

    if saw_cancel.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
        Ok(None)
    } else {
        Ok(Some(out))
    }
}

fn sample_uv(
    u: f32,
    v: f32,
    z: f32,
    dim3: bool,
    settings: &NoiseSettings,
    warp: Option<ExternalWarp<'_>>,
) -> NoiseSample {
    eval_prepared(u, v, z, settings, dim3, warp)
}

fn colorize(sample: &NoiseSample, settings: &NoiseSettings) -> [u8; 4] {
    match settings.color_mode {
        NoiseColorMode::Grayscale => {
            let g = unit_to_u8(sample.value);
            [g, g, g, 255]
        }
        NoiseColorMode::ColorRamp { color_a, color_b } => {
            let t = sample.value.clamp(0.0, 1.0);
            let ch = |a: u8, b: u8| -> u8 {
                (f32::from(a) + (f32::from(b) - f32::from(a)) * t)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            [
                ch(color_a[0], color_b[0]),
                ch(color_a[1], color_b[1]),
                ch(color_a[2], color_b[2]),
                ch(color_a[3], color_b[3]),
            ]
        }
        NoiseColorMode::CellColor => [
            sample.cell_rgb[0],
            sample.cell_rgb[1],
            sample.cell_rgb[2],
            255,
        ],
    }
}

pub(crate) fn rgba_len(width: u32, height: u32) -> Result<usize, NoiseError> {
    if width == 0 || height == 0 {
        return Err(NoiseError::InvalidDimensions { width, height });
    }
    let bytes = (width as u64)
        .checked_mul(height as u64)
        .and_then(|n| n.checked_mul(4))
        .ok_or(NoiseError::DimensionsOverflow { width, height })?;
    if bytes > isize::MAX as u64 {
        return Err(NoiseError::DimensionsOverflow { width, height });
    }
    Ok(bytes as usize)
}
