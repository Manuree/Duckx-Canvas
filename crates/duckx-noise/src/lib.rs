//! Clean-room procedural noise for Duckx Canvas.
//!
//! Coordinates are tile UV. One tile is `[0, 1)`, and `scale` is the number of lattice
//! cells across that tile. `eval_2d` and `eval_3d` are the field. [`CpuBackend`] samples
//! pixel `(px, py)` through [`render_uv`], using the shorter edge as the unit span so
//! cells stay 1:1 square on non-square images while keeping the same preview extent.
//!
//! [`NoiseSettings::sanitized`] is the only place that repairs non-finite or out-of-range
//! inputs. Evaluation calls it once and then trusts the settings.

mod fractal;
mod grain;
mod hash;
mod math;
mod patterns;
mod perlin;
mod render;
mod simplex;
mod value;
mod warp;
mod worley;

#[cfg(feature = "gpu")]
mod gpu;

use std::fmt;
use std::sync::atomic::AtomicBool;

use math::sanitize_f32;

/// 2D field, or a 3D field at a fixed `z` tile coordinate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoiseDimension {
    D2,
    D3 { z: f32 },
}

/// Basis or procedural pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum NoiseKind {
    Value,
    #[default]
    Perlin,
    Simplex,
    Worley,
    Clouds,
    Marble,
    Wood,
    Grunge,
    White,
    Gaussian,
    FilmGrain,
}

/// How octaves stack. `Single` evaluates the basis once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum FractalMode {
    Single,
    #[default]
    Fbm,
    Ridged,
    Billow,
    Turbulence,
}

/// Distance used by Worley feature points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum DistanceMetric {
    #[default]
    Euclidean,
    Manhattan,
    Chebyshev,
}

/// Which Worley distance becomes the octave value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum WorleyFeature {
    #[default]
    F1,
    F2,
    F2MinusF1,
    SmoothF1,
    CellId,
}

/// How a scalar sample becomes straight-alpha RGBA8.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum NoiseColorMode {
    #[default]
    Grayscale,
    ColorRamp {
        color_a: [u8; 4],
        color_b: [u8; 4],
    },
    CellColor,
    Rgb,
}

const RGB_SEED_G: u32 = 0x9e37_79b9;
const RGB_SEED_B: u32 = 0x3c6e_f372;

/// RGBA8 field used as an extra UV offset. Byte 128 is the zero displacement.
#[derive(Clone, Copy, Debug)]
pub struct ExternalWarp<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
    pub strength: f32,
}

/// Scalar sample plus the winning Worley cell, when the kind has cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseSample {
    pub value: f32,
    pub cell_id: u32,
    pub cell_rgb: [u8; 3],
}

/// Full noise request. Pass the value through [`NoiseSettings::sanitized`] before storing
/// a repaired copy. Evaluation does that itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseSettings {
    pub dimension: NoiseDimension,
    pub kind: NoiseKind,
    pub fractal: FractalMode,
    pub seed: u32,
    pub scale: f32,
    pub offset: [f32; 2],
    pub tileable: bool,
    pub octaves: u8,
    pub lacunarity: f32,
    pub persistence: f32,
    pub metric: DistanceMetric,
    pub worley_feature: WorleyFeature,
    pub jitter: f32,
    pub warp_strength: f32,
    pub warp_scale: f32,
    pub contrast: f32,
    pub brightness: f32,
    pub invert: bool,
    pub color_mode: NoiseColorMode,
}

impl Default for NoiseSettings {
    fn default() -> Self {
        Self {
            dimension: NoiseDimension::D2,
            kind: NoiseKind::Perlin,
            fractal: FractalMode::Fbm,
            seed: 0,
            scale: 4.0,
            offset: [0.0, 0.0],
            tileable: false,
            octaves: 4,
            lacunarity: 2.0,
            persistence: 0.5,
            metric: DistanceMetric::Euclidean,
            worley_feature: WorleyFeature::F1,
            jitter: 1.0,
            warp_strength: 0.0,
            warp_scale: 2.0,
            contrast: 1.0,
            brightness: 0.0,
            invert: false,
            color_mode: NoiseColorMode::Grayscale,
        }
    }
}

impl NoiseSettings {
    /// Repairs non-finite and out-of-range fields. This is the only clamp in the crate.
    pub fn sanitized(self) -> Self {
        let mut s = self;
        s.scale = if s.scale.is_finite() && s.scale > 0.0 {
            s.scale.clamp(1.0e-3, 4096.0)
        } else {
            4.0
        };
        s.octaves = s.octaves.clamp(1, 12);
        s.jitter = if s.jitter.is_finite() {
            s.jitter.clamp(0.0, 1.0)
        } else {
            1.0
        };
        s.persistence = if s.persistence.is_finite() {
            s.persistence.clamp(0.0, 1.0)
        } else {
            0.5
        };
        s.contrast = if s.contrast.is_finite() {
            s.contrast.clamp(0.0, 4.0)
        } else {
            1.0
        };
        s.brightness = if s.brightness.is_finite() {
            s.brightness.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        s.warp_strength = if s.warp_strength.is_finite() {
            s.warp_strength.clamp(-4.0, 4.0)
        } else {
            0.0
        };
        s.warp_scale = if s.warp_scale.is_finite() && s.warp_scale > 0.0 {
            s.warp_scale.clamp(1.0e-3, 4096.0)
        } else {
            2.0
        };
        s.offset[0] = sanitize_f32(s.offset[0], 0.0);
        s.offset[1] = sanitize_f32(s.offset[1], 0.0);
        if let NoiseDimension::D3 { z } = s.dimension {
            s.dimension = NoiseDimension::D3 {
                z: sanitize_f32(z, 0.0),
            };
        }
        if !s.lacunarity.is_finite() || s.lacunarity == 0.0 {
            s.lacunarity = 2.0;
        }
        if s.tileable {
            let mut period = s.scale.round().clamp(1.0, 256.0) as u32;
            if period == 0 {
                period = 1;
            }
            if s.kind == NoiseKind::Simplex {
                period = simplex::snap_simplex_period(period);
            }
            let lac =
                fractal::fit_tile_lac(period, s.lacunarity.round().max(2.0) as u32, s.octaves);
            s.scale = period as f32;
            s.lacunarity = lac as f32;
            let mut warp_period = s.warp_scale.round().clamp(1.0, 256.0) as u32;
            if warp_period == 0 {
                warp_period = 1;
            }
            s.warp_scale = warp_period as f32;
        } else if s.lacunarity < 0.0 {
            s.lacunarity = 2.0;
        } else {
            s.lacunarity = s.lacunarity.clamp(0.25, 8.0);
        }
        s
    }
}

/// One RGBA8 render.
pub struct NoiseRenderRequest<'a> {
    pub width: u32,
    pub height: u32,
    pub settings: NoiseSettings,
    pub warp: Option<ExternalWarp<'a>>,
}

/// Failure from a render request. Point evaluation does not return this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoiseError {
    /// Width or height is zero.
    InvalidDimensions { width: u32, height: u32 },
    /// `width * height * 4` does not fit in `isize`.
    DimensionsOverflow { width: u32, height: u32 },
    /// The external warp buffer is empty or shorter than `width * height * 4`.
    InvalidWarp {
        width: u32,
        height: u32,
        bytes: usize,
    },
}

impl fmt::Display for NoiseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDimensions { width, height } => {
                write!(f, "noise image has zero dimension {width}x{height}")
            }
            Self::DimensionsOverflow { width, height } => {
                write!(
                    f,
                    "noise image {width}x{height} overflows the output buffer"
                )
            }
            Self::InvalidWarp {
                width,
                height,
                bytes,
            } => write!(f, "warp image {width}x{height} has {bytes} bytes"),
        }
    }
}

impl std::error::Error for NoiseError {}

/// RGBA8 renderer.
pub trait NoiseBackend {
    fn render_rgba8(
        &self,
        req: &NoiseRenderRequest<'_>,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, NoiseError>;
}

/// Multi-threaded CPU backend. Strips are 64 rows.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuBackend;

impl NoiseBackend for CpuBackend {
    fn render_rgba8(
        &self,
        req: &NoiseRenderRequest<'_>,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, NoiseError> {
        render::render_rgba8(req, cancel)
    }
}

#[cfg(feature = "gpu")]
pub use gpu::{AutoBackend, GpuBackend, gpu_adapter, last_gpu_fallback};

/// The last reason a GPU render used [`CpuBackend`].
///
/// Builds without the `gpu` feature always return `None`.
#[cfg(not(feature = "gpu"))]
pub type AutoBackend = CpuBackend;

/// Name and API of the noise GPU.
///
/// Builds without the `gpu` feature always return `None`.
#[cfg(not(feature = "gpu"))]
pub fn gpu_adapter() -> Option<String> {
    None
}

/// The last reason a GPU render used [`CpuBackend`].
///
/// Builds without the `gpu` feature always return `None`.
#[cfg(not(feature = "gpu"))]
pub fn last_gpu_fallback() -> Option<String> {
    None
}

/// Scalar value of the 2D field.
pub fn eval_2d(x: f32, y: f32, settings: &NoiseSettings) -> f32 {
    eval_sample_2d(x, y, settings).value
}

/// Scalar value of the 3D field. `z` is a tile coordinate, period 1 when tileable.
pub fn eval_3d(x: f32, y: f32, z: f32, settings: &NoiseSettings) -> f32 {
    eval_sample_3d(x, y, z, settings).value
}

/// 2D sample, including a Worley cell when the kind has one.
pub fn eval_sample_2d(x: f32, y: f32, settings: &NoiseSettings) -> NoiseSample {
    let settings = settings.sanitized();
    eval_prepared(x, y, 0.0, &settings, false, None)
}

/// 3D sample. A non-finite `z` is read as 0.
pub fn eval_sample_3d(x: f32, y: f32, z: f32, settings: &NoiseSettings) -> NoiseSample {
    let settings = settings.sanitized();
    eval_prepared(x, y, z, &settings, true, None)
}

/// Aspect-preserving field UV for pixel `(px, py)` in a `width × height` image.
///
/// Uses the shorter edge (`min(width, height)`) as the unit span so cells stay 1:1
/// square on non-square canvases. When `tileable` is `true`, each axis spans an
/// integer multiple of tile units so both edges wrap seamlessly.
pub fn render_uv(px: u32, py: u32, width: u32, height: u32, tileable: bool) -> (f32, f32) {
    let min_dim = width.min(height).max(1) as f32;
    if tileable {
        let span_x = (width as f32 / min_dim).round().max(1.0);
        let span_y = (height as f32 / min_dim).round().max(1.0);
        let u_norm = (px as f32 + 0.5) / width.max(1) as f32;
        let v_norm = (py as f32 + 0.5) / height.max(1) as f32;
        (u_norm * span_x, v_norm * span_y)
    } else {
        ((px as f32 + 0.5) / min_dim, (py as f32 + 0.5) / min_dim)
    }
}

pub(crate) fn eval_prepared(
    x: f32,
    y: f32,
    z: f32,
    settings: &NoiseSettings,
    dim3: bool,
    warp: Option<ExternalWarp<'_>>,
) -> NoiseSample {
    eval_prepared_uv(x, y, z, x, y, settings, dim3, warp)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn eval_prepared_uv(
    x: f32,
    y: f32,
    z: f32,
    warp_u: f32,
    warp_v: f32,
    settings: &NoiseSettings,
    dim3: bool,
    warp: Option<ExternalWarp<'_>>,
) -> NoiseSample {
    let u_raw = prep_coord(x, settings.tileable);
    let v_raw = prep_coord(y, settings.tileable);
    let mut x = u_raw + settings.offset[0];
    let mut y = v_raw + settings.offset[1];
    let mut z = if dim3 {
        prep_coord(z, settings.tileable)
    } else {
        0.0
    };
    if let Some(field) = warp {
        let (dx, dy) = warp::external_delta(&field, warp_u, warp_v, settings.tileable);
        x += dx;
        y += dy;
        if settings.tileable {
            x = math::wrap01(x);
            y = math::wrap01(y);
        }
    }
    (x, y, z) = warp::apply_self(x, y, z, settings, dim3);
    let mut sample = dispatch(settings, x, y, z, dim3);
    sample.value = shape_value(sample.value, settings);
    if settings.color_mode == NoiseColorMode::Rgb {
        let mut sg = *settings;
        sg.seed = settings.seed.wrapping_add(RGB_SEED_G);
        let g = shape_value(dispatch(&sg, x, y, z, dim3).value, &sg);
        let mut sb = *settings;
        sb.seed = settings.seed.wrapping_add(RGB_SEED_B);
        let b = shape_value(dispatch(&sb, x, y, z, dim3).value, &sb);
        sample.cell_rgb = [
            math::unit_to_u8(sample.value),
            math::unit_to_u8(g),
            math::unit_to_u8(b),
        ];
        if !is_cellular(settings.kind) {
            sample.cell_id = 0;
        }
    } else if !is_cellular(settings.kind) {
        let g = math::unit_to_u8(sample.value);
        sample.cell_rgb = [g, g, g];
        sample.cell_id = 0;
    }
    sample
}

fn dispatch(settings: &NoiseSettings, x: f32, y: f32, z: f32, dim3: bool) -> NoiseSample {
    match settings.kind {
        NoiseKind::Value => scalar(fractal::fractal(settings, x, y, z, |lat| {
            value::sample(lat, dim3)
        })),
        NoiseKind::Perlin => scalar(fractal::fractal(settings, x, y, z, |lat| {
            perlin::sample(lat, dim3)
        })),
        NoiseKind::Simplex => scalar(fractal::fractal(settings, x, y, z, |lat| {
            simplex::sample(lat, dim3)
        })),
        NoiseKind::Worley => worley::fractal_sample(settings, x, y, z, dim3),
        NoiseKind::Clouds => scalar(patterns::clouds(settings, x, y, z, dim3)),
        NoiseKind::Marble => scalar(patterns::marble(settings, x, y, z, dim3)),
        NoiseKind::Wood => scalar(patterns::wood(settings, x, y, z, dim3)),
        NoiseKind::Grunge => patterns::grunge(settings, x, y, z, dim3),
        NoiseKind::White => scalar(fractal::fractal(settings, x, y, z, |lat| {
            grain::white_sample(lat, dim3)
        })),
        NoiseKind::Gaussian => scalar(fractal::fractal(settings, x, y, z, |lat| {
            grain::gaussian_sample(lat, dim3)
        })),
        NoiseKind::FilmGrain => scalar(grain::film_grain(settings, x, y, z, dim3)),
    }
}

fn scalar(value: f32) -> NoiseSample {
    NoiseSample {
        value,
        cell_id: 0,
        cell_rgb: [0, 0, 0],
    }
}

fn is_cellular(kind: NoiseKind) -> bool {
    matches!(kind, NoiseKind::Worley | NoiseKind::Grunge)
}

pub(crate) fn shape_value(v: f32, settings: &NoiseSettings) -> f32 {
    let mut v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if settings.invert {
        v = 1.0 - v;
    }
    v = (v - 0.5) * settings.contrast + 0.5 + settings.brightness;
    v.clamp(0.0, 1.0)
}

fn prep_coord(v: f32, tileable: bool) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    if tileable {
        if (0.0..=1.0).contains(&v) || v.abs() <= 8.0 {
            v
        } else {
            math::wrap01(v)
        }
    } else {
        v.clamp(-1.0e6, 1.0e6)
    }
}

#[cfg(test)]
mod tests;
