//! White noise, Gaussian monochrome noise, and variance-preserving film grain.

use crate::fractal::{self, Lattice};
use crate::hash::{hash_to_gaussian, hash_to_unit_f32, hash2, hash3};
use crate::math::{fade_cubic, floor_i32, frac_part, lerp, wrap_index};
use crate::{FractalMode, NoiseSettings};

const INV_6: f32 = 1.0 / 6.0;
const INV_5: f32 = 1.0 / 5.0;

#[inline]
fn cell_hash(lat: Lattice, dim3: bool) -> u32 {
    let ix = wrap_index(floor_i32(lat.x), lat.period);
    let iy = wrap_index(floor_i32(lat.y), lat.period);
    if dim3 {
        let iz = wrap_index(floor_i32(lat.z), lat.period);
        hash3(ix, iy, iz, lat.seed)
    } else {
        hash2(ix, iy, lat.seed)
    }
}

/// Uncorrelated per-cell uniform white noise in `[0, 1)`.
#[inline]
pub(crate) fn white_sample(lat: Lattice, dim3: bool) -> f32 {
    hash_to_unit_f32(cell_hash(lat, dim3))
}

/// Uncorrelated per-cell Gaussian noise centered at `0.5` (`±3σ` spans `[0, 1]`).
#[inline]
pub(crate) fn gaussian_sample(lat: Lattice, dim3: bool) -> f32 {
    (0.5 + hash_to_gaussian(cell_hash(lat, dim3)) * INV_6).clamp(0.0, 1.0)
}

#[inline]
fn grain_axis(s: f32) -> f32 {
    (1.0 - s) * (1.0 - s) + s * s
}

#[inline]
fn corner_gaussian2(ix: i32, iy: i32, period: Option<u32>, seed: u32) -> f32 {
    let ix = wrap_index(ix, period);
    let iy = wrap_index(iy, period);
    hash_to_gaussian(hash2(ix, iy, seed))
}

#[inline]
fn corner_gaussian3(ix: i32, iy: i32, iz: i32, period: Option<u32>, seed: u32) -> f32 {
    let ix = wrap_index(ix, period);
    let iy = wrap_index(iy, period);
    let iz = wrap_index(iz, period);
    hash_to_gaussian(hash3(ix, iy, iz, seed))
}

/// Variance-compensated smooth cubic value noise with Gaussian lattice corners
/// (mean `0`, unit variance `σ = 1` at every sub-pixel coordinate).
pub(crate) fn grain_lattice(lat: Lattice, dim3: bool) -> f32 {
    let x0 = floor_i32(lat.x);
    let y0 = floor_i32(lat.y);
    let sx = fade_cubic(frac_part(lat.x, x0));
    let sy = fade_cubic(frac_part(lat.y, y0));
    if dim3 {
        let z0 = floor_i32(lat.z);
        let sz = fade_cubic(frac_part(lat.z, z0));
        let x00 = lerp(
            corner_gaussian3(x0, y0, z0, lat.period, lat.seed),
            corner_gaussian3(x0.wrapping_add(1), y0, z0, lat.period, lat.seed),
            sx,
        );
        let x10 = lerp(
            corner_gaussian3(x0, y0.wrapping_add(1), z0, lat.period, lat.seed),
            corner_gaussian3(
                x0.wrapping_add(1),
                y0.wrapping_add(1),
                z0,
                lat.period,
                lat.seed,
            ),
            sx,
        );
        let x01 = lerp(
            corner_gaussian3(x0, y0, z0.wrapping_add(1), lat.period, lat.seed),
            corner_gaussian3(
                x0.wrapping_add(1),
                y0,
                z0.wrapping_add(1),
                lat.period,
                lat.seed,
            ),
            sx,
        );
        let x11 = lerp(
            corner_gaussian3(
                x0,
                y0.wrapping_add(1),
                z0.wrapping_add(1),
                lat.period,
                lat.seed,
            ),
            corner_gaussian3(
                x0.wrapping_add(1),
                y0.wrapping_add(1),
                z0.wrapping_add(1),
                lat.period,
                lat.seed,
            ),
            sx,
        );
        let raw = lerp(lerp(x00, x10, sy), lerp(x01, x11, sy), sz);
        let norm = (grain_axis(sx) * grain_axis(sy) * grain_axis(sz)).sqrt();
        raw / norm
    } else {
        let n00 = corner_gaussian2(x0, y0, lat.period, lat.seed);
        let n10 = corner_gaussian2(x0.wrapping_add(1), y0, lat.period, lat.seed);
        let n01 = corner_gaussian2(x0, y0.wrapping_add(1), lat.period, lat.seed);
        let n11 = corner_gaussian2(x0.wrapping_add(1), y0.wrapping_add(1), lat.period, lat.seed);
        let raw = lerp(lerp(n00, n10, sx), lerp(n01, n11, sx), sy);
        let norm = (grain_axis(sx) * grain_axis(sy)).sqrt();
        raw / norm
    }
}

/// Multi-octave variance-preserving film grain in `[0, 1]`.
pub(crate) fn film_grain(settings: &NoiseSettings, x: f32, y: f32, z: f32, dim3: bool) -> f32 {
    if !matches!(settings.fractal, FractalMode::Single | FractalMode::Fbm) {
        return fractal::fractal(settings, x, y, z, |lat| {
            (0.5 + grain_lattice(lat, dim3) * INV_5).clamp(0.0, 1.0)
        });
    }
    let octaves = if settings.fractal == FractalMode::Single {
        1
    } else {
        settings.octaves.max(1)
    };
    let mut freq = settings.scale;
    let mut period = if settings.tileable {
        Some(fractal::period_from_scale(settings.scale))
    } else {
        None
    };
    let lac_int = settings.lacunarity.round().max(2.0) as u32;
    let mut amp = 1.0_f32;
    let mut sum = 0.0_f32;
    let mut norm_sq = 0.0_f32;

    for i in 0..octaves {
        let g = grain_lattice(
            Lattice {
                x: x * freq,
                y: y * freq,
                z: z * freq,
                period,
                seed: settings.seed.wrapping_add(i as u32),
            },
            dim3,
        );
        sum += g * amp;
        norm_sq += amp * amp;
        amp *= settings.persistence;
        if i + 1 == octaves {
            break;
        }
        match period {
            Some(p) => {
                let next = fractal::next_period(p, lac_int);
                period = Some(next);
                freq = next as f32;
            }
            None => freq *= settings.lacunarity,
        }
    }

    let g = if norm_sq <= 0.0 {
        0.0
    } else {
        sum / norm_sq.sqrt()
    };
    (0.5 + g * INV_5).clamp(0.0, 1.0)
}
