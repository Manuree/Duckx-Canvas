//! Procedural noise parameters stored on [`NodeParams::Noise`](super::node_payload::NodeParams).
//!
//! The sampler lives in `duckx-noise`. This module is only the document value.
//! [`NoiseParams::sanitized`] is the only clamp. Every other path trusts it.

use std::hash::{Hash, Hasher};

use super::nodes::SocketKey;

/// `2D` or `3D` sampling. `z` is stored in both modes and used when this is `D3`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NoiseDimension {
    #[default]
    D2,
    D3,
}

impl NoiseDimension {
    pub const ALL: [NoiseDimension; 2] = [NoiseDimension::D2, NoiseDimension::D3];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::D2 => "d2",
            Self::D3 => "d3",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "d2" => Some(Self::D2),
            "d3" => Some(Self::D3),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::D2 => "2D",
            Self::D3 => "3D",
        }
    }
}

/// Lattice basis or procedural pattern.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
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

impl NoiseKind {
    pub const ALL: [NoiseKind; 11] = [
        NoiseKind::Value,
        NoiseKind::Perlin,
        NoiseKind::Simplex,
        NoiseKind::Worley,
        NoiseKind::Clouds,
        NoiseKind::Marble,
        NoiseKind::Wood,
        NoiseKind::Grunge,
        NoiseKind::White,
        NoiseKind::Gaussian,
        NoiseKind::FilmGrain,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Value => "value",
            Self::Perlin => "perlin",
            Self::Simplex => "simplex",
            Self::Worley => "worley",
            Self::Clouds => "clouds",
            Self::Marble => "marble",
            Self::Wood => "wood",
            Self::Grunge => "grunge",
            Self::White => "white",
            Self::Gaussian => "gaussian",
            Self::FilmGrain => "film_grain",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "value" => Some(Self::Value),
            "perlin" => Some(Self::Perlin),
            "simplex" => Some(Self::Simplex),
            "worley" => Some(Self::Worley),
            "clouds" => Some(Self::Clouds),
            "marble" => Some(Self::Marble),
            "wood" => Some(Self::Wood),
            "grunge" => Some(Self::Grunge),
            "white" => Some(Self::White),
            "gaussian" => Some(Self::Gaussian),
            "film_grain" => Some(Self::FilmGrain),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Value => "Value",
            Self::Perlin => "Perlin",
            Self::Simplex => "Simplex",
            Self::Worley => "Worley",
            Self::Clouds => "Clouds",
            Self::Marble => "Marble",
            Self::Wood => "Wood",
            Self::Grunge => "Grunge",
            Self::White => "White",
            Self::Gaussian => "Gaussian",
            Self::FilmGrain => "Film Grain",
        }
    }
}

/// How octaves stack. `Single` is one octave.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NoiseFractal {
    Single,
    #[default]
    Fbm,
    Ridged,
    Billow,
    Turbulence,
}

impl NoiseFractal {
    pub const ALL: [NoiseFractal; 5] = [
        NoiseFractal::Single,
        NoiseFractal::Fbm,
        NoiseFractal::Ridged,
        NoiseFractal::Billow,
        NoiseFractal::Turbulence,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Fbm => "fbm",
            Self::Ridged => "ridged",
            Self::Billow => "billow",
            Self::Turbulence => "turbulence",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "single" => Some(Self::Single),
            "fbm" => Some(Self::Fbm),
            "ridged" => Some(Self::Ridged),
            "billow" => Some(Self::Billow),
            "turbulence" => Some(Self::Turbulence),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Single => "Single",
            Self::Fbm => "fBM",
            Self::Ridged => "Ridged",
            Self::Billow => "Billow",
            Self::Turbulence => "Turbulence",
        }
    }
}

/// Distance used by Worley cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NoiseMetric {
    #[default]
    Euclidean,
    Manhattan,
    Chebyshev,
}

impl NoiseMetric {
    pub const ALL: [NoiseMetric; 3] = [
        NoiseMetric::Euclidean,
        NoiseMetric::Manhattan,
        NoiseMetric::Chebyshev,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Euclidean => "euclidean",
            Self::Manhattan => "manhattan",
            Self::Chebyshev => "chebyshev",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "euclidean" => Some(Self::Euclidean),
            "manhattan" => Some(Self::Manhattan),
            "chebyshev" => Some(Self::Chebyshev),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Euclidean => "Euclidean",
            Self::Manhattan => "Manhattan",
            Self::Chebyshev => "Chebyshev",
        }
    }
}

/// Which Worley distance feature becomes the sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WorleyFeature {
    #[default]
    F1,
    F2,
    F2MinusF1,
    SmoothF1,
    CellId,
}

impl WorleyFeature {
    pub const ALL: [WorleyFeature; 5] = [
        WorleyFeature::F1,
        WorleyFeature::F2,
        WorleyFeature::F2MinusF1,
        WorleyFeature::SmoothF1,
        WorleyFeature::CellId,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::F1 => "f1",
            Self::F2 => "f2",
            Self::F2MinusF1 => "f2_minus_f1",
            Self::SmoothF1 => "smooth_f1",
            Self::CellId => "cell_id",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "f1" => Some(Self::F1),
            "f2" => Some(Self::F2),
            "f2_minus_f1" => Some(Self::F2MinusF1),
            "smooth_f1" => Some(Self::SmoothF1),
            "cell_id" => Some(Self::CellId),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F2MinusF1 => "F2 - F1",
            Self::SmoothF1 => "Smooth F1",
            Self::CellId => "Cell Id",
        }
    }
}

/// How the scalar field becomes pixels. Ramp colors stay stored in every mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NoiseColorMode {
    #[default]
    Grayscale,
    ColorRamp,
    CellColor,
    Rgb,
}

impl NoiseColorMode {
    pub const ALL: [NoiseColorMode; 4] = [
        NoiseColorMode::Grayscale,
        NoiseColorMode::ColorRamp,
        NoiseColorMode::CellColor,
        NoiseColorMode::Rgb,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Grayscale => "grayscale",
            Self::ColorRamp => "color_ramp",
            Self::CellColor => "cell_color",
            Self::Rgb => "rgb",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "grayscale" => Some(Self::Grayscale),
            "color_ramp" => Some(Self::ColorRamp),
            "cell_color" => Some(Self::CellColor),
            "rgb" => Some(Self::Rgb),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Grayscale => "Grayscale",
            Self::ColorRamp => "Color Ramp",
            Self::CellColor => "Cell Color",
            Self::Rgb => "RGB",
        }
    }
}

/// Number inputs that override the matching field. Image is not in this list.
pub const NOISE_NUMBER_SOCKETS: [SocketKey; 11] = [
    SocketKey::WIDTH,
    SocketKey::HEIGHT,
    SocketKey::SCALE,
    SocketKey::SEED,
    SocketKey::Z,
    SocketKey::OCTAVES,
    SocketKey::PERSISTENCE,
    SocketKey::LACUNARITY,
    SocketKey::WARP_STRENGTH,
    SocketKey::CONTRAST,
    SocketKey::BRIGHTNESS,
];

const PARAM_KEYS: &[&str] = &[
    "dimension",
    "z",
    "kind",
    "fractal",
    "seed",
    "scale",
    "offset_x",
    "offset_y",
    "tileable",
    "octaves",
    "lacunarity",
    "persistence",
    "metric",
    "worley_feature",
    "jitter",
    "warp_strength",
    "warp_scale",
    "contrast",
    "brightness",
    "invert",
    "color_mode",
    "color_a",
    "color_b",
    "width",
    "height",
];

/// Authored noise settings. Width and height are the bitmap size when no image is wired.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseParams {
    pub dimension: NoiseDimension,
    /// Used when [`NoiseDimension::D3`]. Kept when the dimension is `D2`.
    pub z: f32,
    pub kind: NoiseKind,
    pub fractal: NoiseFractal,
    /// Lattice seed.
    ///
    /// A Number socket converts through [`Self::seed_from_number`]. Non-finite
    /// values become `0`. Finite values round half away from zero, then clamp
    /// to `0..=u32::MAX`. Graph numbers are `f32`, so integers above `2^24`
    /// are already the nearest `f32` before that rounding.
    pub seed: u32,
    /// Lattice cells across one tile.
    pub scale: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub tileable: bool,
    /// Octave count, clamped to `1..=12` by [`Self::sanitized`].
    pub octaves: u8,
    pub lacunarity: f32,
    pub persistence: f32,
    pub metric: NoiseMetric,
    pub worley_feature: WorleyFeature,
    /// Worley point jitter, clamped to `0..=1` by [`Self::sanitized`].
    pub jitter: f32,
    /// Domain-warp amount. A wired image warps from that image. Otherwise the field warps itself.
    pub warp_strength: f32,
    pub warp_scale: f32,
    pub contrast: f32,
    pub brightness: f32,
    pub invert: bool,
    pub color_mode: NoiseColorMode,
    /// Ramp start. Stored in every color mode so switching modes keeps it.
    pub color_a: [u8; 4],
    /// Ramp end. Stored in every color mode so switching modes keeps it.
    pub color_b: [u8; 4],
    /// Output width when no image is wired. Clamped to `1..=16384`.
    pub width: u32,
    /// Output height when no image is wired. Clamped to `1..=16384`.
    pub height: u32,
}

impl Default for NoiseParams {
    fn default() -> Self {
        Self {
            dimension: NoiseDimension::D2,
            z: 0.0,
            kind: NoiseKind::Perlin,
            fractal: NoiseFractal::Fbm,
            seed: 0,
            scale: 4.0,
            offset_x: 0.0,
            offset_y: 0.0,
            tileable: false,
            octaves: 4,
            lacunarity: 2.0,
            persistence: 0.5,
            metric: NoiseMetric::Euclidean,
            worley_feature: WorleyFeature::F1,
            jitter: 1.0,
            warp_strength: 0.0,
            warp_scale: 2.0,
            contrast: 1.0,
            brightness: 0.0,
            invert: false,
            color_mode: NoiseColorMode::Grayscale,
            color_a: [0, 0, 0, 255],
            color_b: [255, 255, 255, 255],
            width: 512,
            height: 512,
        }
    }
}

impl NoiseParams {
    /// Number sockets that drive a field on this node, in card order.
    pub const NUMBER_SOCKETS: [SocketKey; 11] = NOISE_NUMBER_SOCKETS;

    /// Maps a Number socket onto [`Self::seed`].
    ///
    /// Non-finite values, including infinities, become `0`. Finite values
    /// round half away from zero, then clamp into `0..=u32::MAX`.
    /// `u32::MAX as f64` is the top of that range. A value whose rounded
    /// result is larger clamps to [`u32::MAX`].
    ///
    /// The graph carries `f32`. Integers above `2^24` are already quantized
    /// to the nearest `f32` before this function sees them. `u32::MAX` itself
    /// is not an exact `f32`. That socket arrives as `2^32` and clamps here.
    pub fn seed_from_number(value: f64) -> u32 {
        if !value.is_finite() {
            return 0;
        }
        let rounded = value.round();
        if rounded <= 0.0 {
            0
        } else if rounded >= u32::MAX as f64 {
            u32::MAX
        } else {
            rounded as u32
        }
    }

    /// Writes one Number socket onto the matching field.
    ///
    /// This does not clamp. Call [`Self::sanitized`] after the sockets are applied.
    /// A non-finite width, height, or octave count leaves the stored integer,
    /// because those fields cannot hold NaN. Other non-finite numbers are stored
    /// and repaired by [`Self::sanitized`].
    pub fn apply_number(&mut self, socket: SocketKey, value: f64) {
        match socket.as_str() {
            "width" => {
                if let Some(next) = round_u32(value) {
                    self.width = next;
                }
            }
            "height" => {
                if let Some(next) = round_u32(value) {
                    self.height = next;
                }
            }
            "scale" => self.scale = value as f32,
            "seed" => self.seed = Self::seed_from_number(value),
            "z" => self.z = value as f32,
            "octaves" => {
                if let Some(next) = round_u8(value) {
                    self.octaves = next;
                }
            }
            "persistence" => self.persistence = value as f32,
            "lacunarity" => self.lacunarity = value as f32,
            "warp_strength" => self.warp_strength = value as f32,
            "contrast" => self.contrast = value as f32,
            "brightness" => self.brightness = value as f32,
            _ => {}
        }
    }

    /// Repairs non-finite numbers and clamps the ranges that have a hard bound.
    ///
    /// This is the only clamp. Callers that already hold a sanitized value should
    /// trust it. Tileable period snapping stays in the noise engine.
    ///
    /// - `z`, `offset_x`, `offset_y`: non-finite becomes `0`.
    /// - `scale`: finite and `> 0` clamps to `1e-3..=4096`, otherwise `4`.
    /// - `warp_scale`: finite and `> 0` clamps to `1e-3..=4096`, otherwise `2`.
    /// - `octaves` clamps to `1..=12`.
    /// - `jitter`: finite clamps to `0..=1`, otherwise `1`.
    /// - `persistence`: finite clamps to `0..=1`, otherwise `0.5`.
    /// - `contrast`: finite clamps to `0..=4`, otherwise `1`.
    /// - `brightness`: finite clamps to `-1..=1`, otherwise `0`.
    /// - `warp_strength`: finite clamps to `-4..=4`, otherwise `0`.
    /// - `lacunarity`: non-finite or `0` becomes `2`. When not tileable, a
    ///   negative value becomes `2` and any other value clamps to `0.25..=8`.
    ///   A tileable value is left for the engine to snap.
    /// - `width` and `height` clamp to `1..=16384`.
    /// - `seed` is a `u32` and is left alone. [`Self::seed_from_number`] is the socket boundary.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        Self {
            dimension: self.dimension,
            z: finite_or(self.z, d.z),
            kind: self.kind,
            fractal: self.fractal,
            seed: self.seed,
            scale: positive_clamp(self.scale, 1.0e-3, 4096.0, d.scale),
            offset_x: finite_or(self.offset_x, d.offset_x),
            offset_y: finite_or(self.offset_y, d.offset_y),
            tileable: self.tileable,
            octaves: self.octaves.clamp(1, 12),
            lacunarity: sanitize_lacunarity(self.lacunarity, self.tileable),
            persistence: finite_clamp(self.persistence, 0.0, 1.0, d.persistence),
            metric: self.metric,
            worley_feature: self.worley_feature,
            jitter: finite_clamp(self.jitter, 0.0, 1.0, d.jitter),
            warp_strength: finite_clamp(self.warp_strength, -4.0, 4.0, d.warp_strength),
            warp_scale: positive_clamp(self.warp_scale, 1.0e-3, 4096.0, 2.0),
            contrast: finite_clamp(self.contrast, 0.0, 4.0, d.contrast),
            brightness: finite_clamp(self.brightness, -1.0, 1.0, d.brightness),
            invert: self.invert,
            color_mode: self.color_mode,
            color_a: self.color_a,
            color_b: self.color_b,
            width: self.width.clamp(1, 16_384),
            height: self.height.clamp(1, 16_384),
        }
    }

    pub fn hash_bits<H: Hasher>(&self, state: &mut H) {
        self.dimension.hash(state);
        self.z.to_bits().hash(state);
        self.kind.hash(state);
        self.fractal.hash(state);
        self.seed.hash(state);
        self.scale.to_bits().hash(state);
        self.offset_x.to_bits().hash(state);
        self.offset_y.to_bits().hash(state);
        self.tileable.hash(state);
        self.octaves.hash(state);
        self.lacunarity.to_bits().hash(state);
        self.persistence.to_bits().hash(state);
        self.metric.hash(state);
        self.worley_feature.hash(state);
        self.jitter.to_bits().hash(state);
        self.warp_strength.to_bits().hash(state);
        self.warp_scale.to_bits().hash(state);
        self.contrast.to_bits().hash(state);
        self.brightness.to_bits().hash(state);
        self.invert.hash(state);
        self.color_mode.hash(state);
        self.color_a.hash(state);
        self.color_b.hash(state);
        self.width.hash(state);
        self.height.hash(state);
    }

    pub fn is_param_key(key: &str) -> bool {
        PARAM_KEYS.contains(&key)
    }

    pub fn is_key_default(&self, key: &str) -> bool {
        let d = Self::default();
        match key {
            "dimension" => self.dimension == d.dimension,
            "z" => f32_eq(self.z, d.z),
            "kind" => self.kind == d.kind,
            "fractal" => self.fractal == d.fractal,
            "seed" => self.seed == d.seed,
            "scale" => f32_eq(self.scale, d.scale),
            "offset_x" => f32_eq(self.offset_x, d.offset_x),
            "offset_y" => f32_eq(self.offset_y, d.offset_y),
            "tileable" => self.tileable == d.tileable,
            "octaves" => self.octaves == d.octaves,
            "lacunarity" => f32_eq(self.lacunarity, d.lacunarity),
            "persistence" => f32_eq(self.persistence, d.persistence),
            "metric" => self.metric == d.metric,
            "worley_feature" => self.worley_feature == d.worley_feature,
            "jitter" => f32_eq(self.jitter, d.jitter),
            "warp_strength" => f32_eq(self.warp_strength, d.warp_strength),
            "warp_scale" => f32_eq(self.warp_scale, d.warp_scale),
            "contrast" => f32_eq(self.contrast, d.contrast),
            "brightness" => f32_eq(self.brightness, d.brightness),
            "invert" => self.invert == d.invert,
            "color_mode" => self.color_mode == d.color_mode,
            "color_a" => self.color_a == d.color_a,
            "color_b" => self.color_b == d.color_b,
            "width" => self.width == d.width,
            "height" => self.height == d.height,
            _ => true,
        }
    }

    pub fn reset_key(&mut self, key: &str) {
        let d = Self::default();
        match key {
            "dimension" => self.dimension = d.dimension,
            "z" => self.z = d.z,
            "kind" => self.kind = d.kind,
            "fractal" => self.fractal = d.fractal,
            "seed" => self.seed = d.seed,
            "scale" => self.scale = d.scale,
            "offset_x" => self.offset_x = d.offset_x,
            "offset_y" => self.offset_y = d.offset_y,
            "tileable" => self.tileable = d.tileable,
            "octaves" => self.octaves = d.octaves,
            "lacunarity" => self.lacunarity = d.lacunarity,
            "persistence" => self.persistence = d.persistence,
            "metric" => self.metric = d.metric,
            "worley_feature" => self.worley_feature = d.worley_feature,
            "jitter" => self.jitter = d.jitter,
            "warp_strength" => self.warp_strength = d.warp_strength,
            "warp_scale" => self.warp_scale = d.warp_scale,
            "contrast" => self.contrast = d.contrast,
            "brightness" => self.brightness = d.brightness,
            "invert" => self.invert = d.invert,
            "color_mode" => self.color_mode = d.color_mode,
            "color_a" => self.color_a = d.color_a,
            "color_b" => self.color_b = d.color_b,
            "width" => self.width = d.width,
            "height" => self.height = d.height,
            _ => {}
        }
    }

    /// Restores every field that is not currently driven by a wire.
    pub fn reset_undriven(&mut self, is_driven: impl Fn(SocketKey) -> bool) {
        for key in PARAM_KEYS {
            if socket_for_key(key).is_some_and(&is_driven) {
                continue;
            }
            self.reset_key(key);
        }
    }
}

fn socket_for_key(key: &str) -> Option<SocketKey> {
    match key {
        "width" => Some(SocketKey::WIDTH),
        "height" => Some(SocketKey::HEIGHT),
        "scale" => Some(SocketKey::SCALE),
        "seed" => Some(SocketKey::SEED),
        "z" => Some(SocketKey::Z),
        "octaves" => Some(SocketKey::OCTAVES),
        "persistence" => Some(SocketKey::PERSISTENCE),
        "lacunarity" => Some(SocketKey::LACUNARITY),
        "warp_strength" => Some(SocketKey::WARP_STRENGTH),
        "contrast" => Some(SocketKey::CONTRAST),
        "brightness" => Some(SocketKey::BRIGHTNESS),
        _ => None,
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn finite_clamp(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

fn positive_clamp(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value.clamp(min, max)
    } else {
        fallback
    }
}

fn sanitize_lacunarity(value: f32, tileable: bool) -> f32 {
    if !value.is_finite() || value == 0.0 {
        return 2.0;
    }
    if tileable {
        return value;
    }
    if value < 0.0 {
        2.0
    } else {
        value.clamp(0.25, 8.0)
    }
}

fn f32_eq(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-4
}

fn round_u32(value: f64) -> Option<u32> {
    if !value.is_finite() {
        return None;
    }
    if value.round() <= 0.0 {
        return Some(0);
    }
    if value.round() >= u32::MAX as f64 {
        return Some(u32::MAX);
    }
    Some(value.round() as u32)
}

fn round_u8(value: f64) -> Option<u8> {
    if !value.is_finite() {
        return None;
    }
    if value.round() <= 0.0 {
        return Some(0);
    }
    if value.round() >= u8::MAX as f64 {
        return Some(u8::MAX);
    }
    Some(value.round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_enum_ids_round_trip() {
        for value in NoiseDimension::ALL {
            assert_eq!(NoiseDimension::parse(value.as_str()), Some(value));
            assert!(!value.label().is_empty());
        }
        for value in NoiseKind::ALL {
            assert_eq!(NoiseKind::parse(value.as_str()), Some(value));
        }
        for value in NoiseFractal::ALL {
            assert_eq!(NoiseFractal::parse(value.as_str()), Some(value));
        }
        for value in NoiseMetric::ALL {
            assert_eq!(NoiseMetric::parse(value.as_str()), Some(value));
        }
        for value in WorleyFeature::ALL {
            assert_eq!(WorleyFeature::parse(value.as_str()), Some(value));
        }
        for value in NoiseColorMode::ALL {
            assert_eq!(NoiseColorMode::parse(value.as_str()), Some(value));
        }
        assert_eq!(NoiseKind::parse("nope"), None);
        assert_eq!(NoiseKind::default(), NoiseKind::Perlin);
        assert_eq!(NoiseFractal::default(), NoiseFractal::Fbm);
    }

    #[test]
    fn sanitized_repairs_non_finite_and_out_of_range_values() {
        let broken = NoiseParams {
            z: f32::NAN,
            offset_x: f32::INFINITY,
            offset_y: f32::NEG_INFINITY,
            scale: 0.0,
            lacunarity: f32::NAN,
            warp_scale: f32::NAN,
            persistence: f32::INFINITY,
            jitter: f32::NAN,
            warp_strength: f32::NAN,
            contrast: f32::NEG_INFINITY,
            brightness: f32::NAN,
            octaves: 0,
            width: 0,
            height: 99_999,
            seed: 41,
            tileable: true,
            invert: true,
            kind: NoiseKind::Wood,
            ..NoiseParams::default()
        };
        let fixed = broken.sanitized();
        assert_eq!(fixed.z, 0.0);
        assert_eq!(fixed.offset_x, 0.0);
        assert_eq!(fixed.offset_y, 0.0);
        assert_eq!(fixed.scale, 4.0);
        assert_eq!(fixed.lacunarity, 2.0);
        assert_eq!(fixed.warp_scale, 2.0);
        assert_eq!(fixed.persistence, 0.5);
        assert_eq!(fixed.jitter, 1.0);
        assert_eq!(fixed.warp_strength, 0.0);
        assert_eq!(fixed.contrast, 1.0);
        assert_eq!(fixed.brightness, 0.0);
        assert_eq!(fixed.octaves, 1);
        assert_eq!(fixed.width, 1);
        assert_eq!(fixed.height, 16_384);
        assert_eq!(fixed.seed, 41);
        assert!(fixed.tileable);
        assert!(fixed.invert);
        assert_eq!(fixed.kind, NoiseKind::Wood);

        let high = NoiseParams {
            octaves: 40,
            jitter: 3.0,
            persistence: -0.25,
            scale: 0.25,
            contrast: -0.5,
            warp_strength: 9.0,
            brightness: 3.0,
            lacunarity: 0.1,
            warp_scale: 9_000.0,
            ..NoiseParams::default()
        }
        .sanitized();
        assert_eq!(high.octaves, 12);
        assert_eq!(high.jitter, 1.0);
        assert_eq!(high.persistence, 0.0);
        assert_eq!(high.scale, 0.25);
        assert_eq!(high.contrast, 0.0);
        assert_eq!(high.warp_strength, 4.0);
        assert_eq!(high.brightness, 1.0);
        assert_eq!(high.lacunarity, 0.25);
        assert_eq!(high.warp_scale, 4096.0);

        let low_jitter = NoiseParams {
            jitter: -0.2,
            scale: 1.0e-6,
            warp_strength: -9.0,
            brightness: -3.0,
            lacunarity: -3.0,
            persistence: 2.0,
            ..NoiseParams::default()
        }
        .sanitized();
        assert_eq!(low_jitter.jitter, 0.0);
        assert_eq!(low_jitter.scale, 1.0e-3);
        assert_eq!(low_jitter.warp_strength, -4.0);
        assert_eq!(low_jitter.brightness, -1.0);
        assert_eq!(low_jitter.lacunarity, 2.0);
        assert_eq!(low_jitter.persistence, 1.0);

        let tileable = NoiseParams {
            tileable: true,
            lacunarity: 3.3,
            scale: 4.4,
            ..NoiseParams::default()
        }
        .sanitized();
        assert!(tileable.tileable);
        assert_eq!(tileable.lacunarity, 3.3);
        assert_eq!(tileable.scale, 4.4);

        let huge_scale = NoiseParams {
            scale: 10_000.0,
            ..NoiseParams::default()
        }
        .sanitized();
        assert_eq!(huge_scale.scale, 4096.0);
    }

    #[test]
    fn seed_from_number_rounds_then_clamps() {
        assert_eq!(NoiseParams::seed_from_number(0.0), 0);
        assert_eq!(NoiseParams::seed_from_number(-4.0), 0);
        assert_eq!(NoiseParams::seed_from_number(7.6), 8);
        assert_eq!(NoiseParams::seed_from_number(7.4), 7);
        assert_eq!(NoiseParams::seed_from_number(1.5), 2);
        assert_eq!(NoiseParams::seed_from_number(f64::NAN), 0);
        assert_eq!(NoiseParams::seed_from_number(f64::INFINITY), 0);
        assert_eq!(NoiseParams::seed_from_number(f64::NEG_INFINITY), 0);
        assert_eq!(
            NoiseParams::seed_from_number(u32::MAX as f64 + 10.0),
            u32::MAX
        );
        assert_eq!(
            NoiseParams::seed_from_number(f64::from(u32::MAX as f32)),
            u32::MAX
        );
        assert_eq!(NoiseParams::seed_from_number(u32::MAX as f64), u32::MAX);
    }
}
