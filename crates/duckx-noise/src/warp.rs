//! Domain warp. Self-warp is one fBM of Perlin per axis. External warp reads an RGBA8 field.

use crate::fractal::{self, Lattice};
use crate::math::wrap01;
use crate::perlin;
use crate::{ExternalWarp, FractalMode, NoiseKind, NoiseSettings};

pub(crate) fn apply_self(
    x: f32,
    y: f32,
    z: f32,
    settings: &NoiseSettings,
    dim3: bool,
) -> (f32, f32, f32) {
    let strength = settings.warp_strength;
    if strength == 0.0 {
        return (x, y, z);
    }
    let mut warp_settings = *settings;
    warp_settings.kind = NoiseKind::Perlin;
    warp_settings.fractal = FractalMode::Fbm;
    warp_settings.scale = settings.warp_scale;
    warp_settings.warp_strength = 0.0;
    warp_settings.invert = false;
    warp_settings.contrast = 1.0;
    warp_settings.brightness = 0.0;
    warp_settings.offset = [0.0, 0.0];

    let (dx, dy, dz) = {
        let mut axis = |salt: u32| -> f32 {
            warp_settings.seed = settings.seed.wrapping_add(salt);
            let n = fractal::fractal(&warp_settings, x, y, z, |lat: Lattice| {
                perlin::sample(lat, dim3)
            });
            (n - 0.5) * 2.0 * strength
        };
        let dx = axis(0x1000);
        let dy = axis(0x2000);
        let dz = if dim3 { axis(0x3000) } else { 0.0 };
        (dx, dy, dz)
    };
    let mut x = x + dx;
    let mut y = y + dy;
    let mut z = z + dz;
    if settings.tileable {
        x = wrap01(x);
        y = wrap01(y);
        z = wrap01(z);
    }
    (x, y, z)
}

/// `(r - 128, g - 128) / 128 * strength * alpha`. Byte 128 is an exact zero offset.
pub(crate) fn external_delta(
    warp: &ExternalWarp<'_>,
    u: f32,
    v: f32,
    tileable: bool,
) -> (f32, f32) {
    let strength = if warp.strength.is_finite() {
        warp.strength
    } else {
        0.0
    };
    if strength == 0.0 || warp.width == 0 || warp.height == 0 {
        return (0.0, 0.0);
    }
    let (su, sv) = if tileable {
        (wrap01(u), wrap01(v))
    } else {
        (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0))
    };
    let px = bilinear(warp, su, sv, tileable);
    let alpha = px[3] / 255.0;
    let scale = strength * alpha;
    let rx = (px[0] - 128.0) / 128.0;
    let gy = (px[1] - 128.0) / 128.0;
    (rx * scale, gy * scale)
}

fn bilinear(warp: &ExternalWarp<'_>, u: f32, v: f32, tileable: bool) -> [f32; 4] {
    let w = warp.width as i32;
    let h = warp.height as i32;
    let x = u * warp.width as f32 - 0.5;
    let y = v * warp.height as f32 - 0.5;
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let tx = (x - x0 as f32).clamp(0.0, 1.0);
    let ty = (y - y0 as f32).clamp(0.0, 1.0);
    let at = |ix: i32, iy: i32| -> [f32; 4] {
        let sx = if tileable {
            ix.rem_euclid(w)
        } else {
            ix.clamp(0, w - 1)
        };
        let sy = if tileable {
            iy.rem_euclid(h)
        } else {
            iy.clamp(0, h - 1)
        };
        let i = ((sy as u32 * warp.width + sx as u32) * 4) as usize;
        [
            warp.rgba[i] as f32,
            warp.rgba[i + 1] as f32,
            warp.rgba[i + 2] as f32,
            warp.rgba[i + 3] as f32,
        ]
    };
    let c00 = at(x0, y0);
    let c10 = at(x0 + 1, y0);
    let c01 = at(x0, y0 + 1);
    let c11 = at(x0 + 1, y0 + 1);
    let mut out = [0.0; 4];
    for c in 0..4 {
        let a = c00[c] + (c10[c] - c00[c]) * tx;
        let b = c01[c] + (c11[c] - c01[c]) * tx;
        out[c] = a + (b - a) * ty;
    }
    out
}

pub(crate) fn validate_warp(warp: &ExternalWarp<'_>) -> Result<(), crate::NoiseError> {
    if warp.width == 0 || warp.height == 0 {
        return Err(crate::NoiseError::InvalidWarp {
            width: warp.width,
            height: warp.height,
            bytes: warp.rgba.len(),
        });
    }
    let need = (warp.width as u64)
        .checked_mul(warp.height as u64)
        .and_then(|n| n.checked_mul(4))
        .ok_or(crate::NoiseError::InvalidWarp {
            width: warp.width,
            height: warp.height,
            bytes: warp.rgba.len(),
        })?;
    if (warp.rgba.len() as u64) < need {
        return Err(crate::NoiseError::InvalidWarp {
            width: warp.width,
            height: warp.height,
            bytes: warp.rgba.len(),
        });
    }
    Ok(())
}
