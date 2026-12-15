//! Worley cellular noise. One feature point per lattice cell, searched in the 3-wide neighborhood.

use crate::fractal::{self, Lattice};
use crate::hash::{cell_rgb, hash_to_unit_f32, hash2, hash3, unit_channel};
use crate::math::{floor_i32, frac_part, smin_poly, wrap_index};
use crate::{DistanceMetric, FractalMode, NoiseSample, NoiseSettings, WorleyFeature};

#[derive(Clone, Copy, Debug)]
pub(crate) struct WorleySample {
    pub value: f32,
    pub cell_id: u32,
    pub cell_rgb: [u8; 3],
}

impl Default for WorleySample {
    fn default() -> Self {
        Self {
            value: 0.0,
            cell_id: 0,
            cell_rgb: [0, 0, 0],
        }
    }
}

pub(crate) fn fractal_sample(
    settings: &NoiseSettings,
    x: f32,
    y: f32,
    z: f32,
    dim3: bool,
) -> NoiseSample {
    let mut settings_eval = *settings;
    if settings.worley_feature == WorleyFeature::CellId {
        settings_eval.fractal = FractalMode::Single;
        settings_eval.octaves = 1;
    }
    let mut primary = WorleySample::default();
    let mut seen = false;
    let value = fractal::fractal(&settings_eval, x, y, z, |lat| {
        let cell = sample_lattice(lat, settings, dim3);
        if !seen {
            primary = cell;
            seen = true;
        }
        cell.value
    });
    NoiseSample {
        value,
        cell_id: primary.cell_id,
        cell_rgb: primary.cell_rgb,
    }
}

pub(crate) fn sample_lattice(lat: Lattice, settings: &NoiseSettings, dim3: bool) -> WorleySample {
    if dim3 {
        sample3(lat, settings)
    } else {
        sample2(lat, settings)
    }
}

fn sample2(lat: Lattice, settings: &NoiseSettings) -> WorleySample {
    let xi = floor_i32(lat.x);
    let yi = floor_i32(lat.y);
    let fx = frac_part(lat.x, xi);
    let fy = frac_part(lat.y, yi);
    let mut best = CellHit::new();
    for dy in -1..=1 {
        for dx in -1..=1 {
            let ix = wrap_index(xi.wrapping_add(dx), lat.period);
            let iy = wrap_index(yi.wrapping_add(dy), lat.period);
            let id = hash2(ix, iy, lat.seed);
            let jx = (unit_channel(id, 1) - 0.5) * settings.jitter;
            let jy = (unit_channel(id, 2) - 0.5) * settings.jitter;
            let px = dx as f32 + 0.5 + jx - fx;
            let py = dy as f32 + 0.5 + jy - fy;
            best.consider(dist2(px, py, settings.metric), id);
        }
    }
    finish(best, settings, false)
}

fn sample3(lat: Lattice, settings: &NoiseSettings) -> WorleySample {
    let xi = floor_i32(lat.x);
    let yi = floor_i32(lat.y);
    let zi = floor_i32(lat.z);
    let fx = frac_part(lat.x, xi);
    let fy = frac_part(lat.y, yi);
    let fz = frac_part(lat.z, zi);
    let mut best = CellHit::new();
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let ix = wrap_index(xi.wrapping_add(dx), lat.period);
                let iy = wrap_index(yi.wrapping_add(dy), lat.period);
                let iz = wrap_index(zi.wrapping_add(dz), lat.period);
                let id = hash3(ix, iy, iz, lat.seed);
                let jx = (unit_channel(id, 1) - 0.5) * settings.jitter;
                let jy = (unit_channel(id, 2) - 0.5) * settings.jitter;
                let jz = (unit_channel(id, 3) - 0.5) * settings.jitter;
                let px = dx as f32 + 0.5 + jx - fx;
                let py = dy as f32 + 0.5 + jy - fy;
                let pz = dz as f32 + 0.5 + jz - fz;
                best.consider(dist3(px, py, pz, settings.metric), id);
            }
        }
    }
    finish(best, settings, true)
}

struct CellHit {
    f1: f32,
    f2: f32,
    smooth: f32,
    id: u32,
    started: bool,
}

impl CellHit {
    fn new() -> Self {
        Self {
            f1: f32::MAX,
            f2: f32::MAX,
            smooth: 0.0,
            id: 0,
            started: false,
        }
    }

    fn consider(&mut self, d: f32, id: u32) {
        let d = if d.is_finite() { d.max(0.0) } else { 0.0 };
        if !self.started {
            self.smooth = d;
            self.started = true;
        } else {
            self.smooth = smin_poly(self.smooth, d, 0.2);
        }
        if d < self.f1 || (d == self.f1 && id < self.id) {
            self.f2 = self.f1;
            self.f1 = d;
            self.id = id;
        } else if d < self.f2 {
            self.f2 = d;
        }
    }
}

fn finish(hit: CellHit, settings: &NoiseSettings, dim3: bool) -> WorleySample {
    let id = hit.id;
    let value = match settings.worley_feature {
        WorleyFeature::F1 => norm_dist(hit.f1, settings.metric, dim3),
        WorleyFeature::F2 => norm_dist(hit.f2, settings.metric, dim3),
        WorleyFeature::F2MinusF1 => norm_dist((hit.f2 - hit.f1).max(0.0), settings.metric, dim3),
        WorleyFeature::SmoothF1 => norm_dist(hit.smooth.max(0.0), settings.metric, dim3),
        WorleyFeature::CellId => hash_to_unit_f32(id),
    };
    WorleySample {
        value,
        cell_id: id,
        cell_rgb: cell_rgb(id),
    }
}

fn dist2(x: f32, y: f32, metric: DistanceMetric) -> f32 {
    match metric {
        DistanceMetric::Euclidean => (x * x + y * y).sqrt(),
        DistanceMetric::Manhattan => x.abs() + y.abs(),
        DistanceMetric::Chebyshev => x.abs().max(y.abs()),
    }
}

fn dist3(x: f32, y: f32, z: f32, metric: DistanceMetric) -> f32 {
    match metric {
        DistanceMetric::Euclidean => (x * x + y * y + z * z).sqrt(),
        DistanceMetric::Manhattan => x.abs() + y.abs() + z.abs(),
        DistanceMetric::Chebyshev => x.abs().max(y.abs()).max(z.abs()),
    }
}

fn norm_dist(d: f32, metric: DistanceMetric, dim3: bool) -> f32 {
    // Divisor is the jitter-0 distance from a cell center to a cell corner.
    let limit = match (metric, dim3) {
        (DistanceMetric::Euclidean, false) => std::f32::consts::FRAC_1_SQRT_2,
        (DistanceMetric::Euclidean, true) => 0.5 * 3.0_f32.sqrt(),
        (DistanceMetric::Manhattan, false) => 1.0,
        (DistanceMetric::Manhattan, true) => 1.5,
        (DistanceMetric::Chebyshev, _) => 0.5,
    };
    (d / limit).clamp(0.0, 1.0)
}
