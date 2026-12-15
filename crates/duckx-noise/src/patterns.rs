//! Procedural patterns. Each one is a pure function of a basis the fractal loop already tiles.

use crate::fractal::{self, Lattice};
use crate::math::{fade_cubic, sin_turns};
use crate::perlin;
use crate::value;
use crate::worley::{self, WorleySample};
use crate::{NoiseSample, NoiseSettings};

pub(crate) fn clouds(settings: &NoiseSettings, x: f32, y: f32, z: f32, dim3: bool) -> f32 {
    let n = fractal::fractal(settings, x, y, z, |lat| perlin::sample(lat, dim3));
    let soft = fade_cubic(n);
    let puff = (n * 2.0 - 1.0).abs();
    (soft * 0.7 + puff * 0.3).clamp(0.0, 1.0)
}

pub(crate) fn marble(settings: &NoiseSettings, x: f32, y: f32, z: f32, dim3: bool) -> f32 {
    let n = fractal::fractal(settings, x, y, z, |lat| perlin::sample(lat, dim3));
    let freq = vein_freq(settings);
    let along = x + y + if dim3 { z } else { 0.0 };
    let turns = along * freq + (n - 0.5) * 2.0;
    sin_turns(turns) * 0.5 + 0.5
}

pub(crate) fn wood(settings: &NoiseSettings, x: f32, y: f32, z: f32, dim3: bool) -> f32 {
    let grain = fractal::fractal(settings, x, y, z, |lat| perlin::sample(lat, dim3));
    let turns = if settings.tileable {
        let sx = sin_turns(x);
        let sy = sin_turns(y);
        let radial = (sx * sx + sy * sy).sqrt();
        let axial = if dim3 { sin_turns(z) } else { 0.0 };
        radial * settings.scale + axial * 0.35 + (grain - 0.5) * 0.5
    } else {
        let dx = x - 0.5;
        let dy = y - 0.5;
        let radial = (dx * dx + dy * dy).sqrt();
        let axial = if dim3 { z } else { 0.0 };
        radial * settings.scale + axial * settings.scale * 0.15 + (grain - 0.5) * 0.35
    };
    sin_turns(turns) * 0.5 + 0.5
}

pub(crate) fn grunge(settings: &NoiseSettings, x: f32, y: f32, z: f32, dim3: bool) -> NoiseSample {
    let blotch = fractal::fractal(settings, x, y, z, |lat| perlin::sample(lat, dim3));
    let cells = worley_at(settings, x, y, z, dim3, 2);
    let speckle = value_at(settings, x, y, z, dim3, 4, settings.seed.wrapping_add(99));
    let mixed = blotch * 0.58 + cells.value * 0.27 + speckle * 0.15;
    let value = ((mixed - 0.5) * 1.45 + 0.5).clamp(0.0, 1.0);
    NoiseSample {
        value,
        cell_id: cells.cell_id,
        cell_rgb: cells.cell_rgb,
    }
}

fn vein_freq(settings: &NoiseSettings) -> f32 {
    if settings.tileable {
        settings.scale.round().max(1.0)
    } else {
        settings.scale.max(1.0e-3)
    }
}

fn value_at(
    settings: &NoiseSettings,
    x: f32,
    y: f32,
    z: f32,
    dim3: bool,
    mul: u32,
    seed: u32,
) -> f32 {
    let (freq, period) = scaled_freq(settings, mul);
    value::sample(
        Lattice {
            x: x * freq,
            y: y * freq,
            z: z * freq,
            period,
            seed,
        },
        dim3,
    )
}

fn worley_at(
    settings: &NoiseSettings,
    x: f32,
    y: f32,
    z: f32,
    dim3: bool,
    mul: u32,
) -> WorleySample {
    let (freq, period) = scaled_freq(settings, mul);
    worley::sample_lattice(
        Lattice {
            x: x * freq,
            y: y * freq,
            z: z * freq,
            period,
            seed: settings.seed.wrapping_add(mul),
        },
        settings,
        dim3,
    )
}

fn scaled_freq(settings: &NoiseSettings, mul: u32) -> (f32, Option<u32>) {
    if settings.tileable {
        let base = settings.scale.round().max(1.0) as u32;
        let period = base.saturating_mul(mul).max(1);
        (period as f32, Some(period))
    } else {
        (settings.scale * mul as f32, None)
    }
}
