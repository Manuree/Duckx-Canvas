//! One octave loop for every pattern. The basis is a closure so warp and kinds share it.

use crate::math::MAX_PERIOD;
use crate::{FractalMode, NoiseSettings};

/// Lattice-space sample for one octave. `period` is the toroidal cell count, or `None`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lattice {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub period: Option<u32>,
    pub seed: u32,
}

pub(crate) fn fractal<F>(settings: &NoiseSettings, x: f32, y: f32, z: f32, mut basis: F) -> f32
where
    F: FnMut(Lattice) -> f32,
{
    let octaves = if settings.fractal == FractalMode::Single {
        1
    } else {
        settings.octaves.max(1)
    };
    let mut freq = settings.scale;
    let mut period = if settings.tileable {
        Some(period_from_scale(settings.scale))
    } else {
        None
    };
    let lac_int = settings.lacunarity.round().max(2.0) as u32;
    let mut amp = 1.0_f32;
    let mut sum = 0.0_f32;
    let mut norm = 0.0_f32;

    for i in 0..octaves {
        let n = basis(Lattice {
            x: x * freq,
            y: y * freq,
            z: z * freq,
            period,
            seed: settings.seed.wrapping_add(i as u32),
        });
        let shaped = shape(settings.fractal, n);
        sum += shaped * amp;
        norm += amp;
        amp *= settings.persistence;
        if i + 1 == octaves {
            break;
        }
        match period {
            Some(p) => {
                let next = next_period(p, lac_int);
                period = Some(next);
                freq = next as f32;
            }
            None => freq *= settings.lacunarity,
        }
    }

    if norm <= 0.0 {
        0.0
    } else {
        (sum / norm).clamp(0.0, 1.0)
    }
}

fn shape(mode: FractalMode, n: f32) -> f32 {
    let n = if n.is_finite() {
        n.clamp(0.0, 1.0)
    } else {
        0.0
    };
    match mode {
        FractalMode::Single | FractalMode::Fbm => n,
        FractalMode::Ridged => 1.0 - (n * 2.0 - 1.0).abs(),
        FractalMode::Billow => (n * 2.0 - 1.0).abs(),
        // Squared billow. The plan names turbulence and does not give a second formula.
        FractalMode::Turbulence => {
            let s = (n * 2.0 - 1.0).abs();
            s * s
        }
    }
}

pub(crate) fn period_from_scale(scale: f32) -> u32 {
    let p = scale.round() as u32;
    if p == 0 { 1 } else { p }
}

pub(crate) fn next_period(period: u32, lac: u32) -> u32 {
    let lac = lac.max(2);
    match (period as u64).checked_mul(lac as u64) {
        Some(v) if (1..=u64::from(MAX_PERIOD)).contains(&v) => v as u32,
        _ => period.max(1),
    }
}

/// Largest integer lacunarity `>= 2` whose last octave still fits in [`MAX_PERIOD`].
pub(crate) fn fit_tile_lac(period0: u32, lac: u32, octaves: u8) -> u32 {
    let mut lac = lac.max(2);
    while lac > 2 && !product_fits(period0, lac, octaves) {
        lac -= 1;
    }
    lac
}

fn product_fits(period0: u32, lac: u32, octaves: u8) -> bool {
    let mut p = period0.max(1) as u64;
    let steps = octaves.saturating_sub(1);
    for _ in 0..steps {
        match p.checked_mul(lac as u64) {
            Some(v) if v <= MAX_PERIOD as u64 => p = v,
            _ => return false,
        }
    }
    true
}
