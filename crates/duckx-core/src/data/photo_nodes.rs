//! Photo-editing node parameters, enums, sanitization, hashing, and shared curve math.

use std::hash::{Hash, Hasher};

fn hash_f32(value: f32, hasher: &mut impl Hasher) {
    let v = if value == 0.0 { 0.0 } else { value };
    v.to_bits().hash(hasher);
}

fn clamp_finite(value: f32, min: f32, max: f32, default: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default
    }
}

/// Wrap a hue into `[0, 360]`. An exact `360` stays `360` so a slider whose
/// range ends at 360 does not snap back to 0 when dragged to the far end.
fn wrap_hue_degrees(hue: f32, fallback: f32) -> f32 {
    if !hue.is_finite() {
        return fallback;
    }
    if hue == 360.0 {
        360.0
    } else {
        hue.rem_euclid(360.0)
    }
}

/// Active channel tab for [`ToneCurveParams`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CurveChannel {
    #[default]
    Master,
    Red,
    Green,
    Blue,
    Luma,
}

impl CurveChannel {
    pub const ALL: [CurveChannel; 5] = [
        CurveChannel::Master,
        CurveChannel::Red,
        CurveChannel::Green,
        CurveChannel::Blue,
        CurveChannel::Luma,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Master => "master",
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Luma => "luma",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "master" | "rgb" => Some(Self::Master),
            "red" | "r" => Some(Self::Red),
            "green" | "g" => Some(Self::Green),
            "blue" | "b" => Some(Self::Blue),
            "luma" | "luminance" | "l" => Some(Self::Luma),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Master => "RGB",
            Self::Red => "R",
            Self::Green => "G",
            Self::Blue => "B",
            Self::Luma => "Luma",
        }
    }
}

/// Eight selective HSL color bands for [`ColorMixerParams`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorBand {
    #[default]
    Red,
    Orange,
    Yellow,
    Green,
    Aqua,
    Blue,
    Purple,
    Magenta,
}

impl ColorBand {
    pub const ALL: [ColorBand; 8] = [
        ColorBand::Red,
        ColorBand::Orange,
        ColorBand::Yellow,
        ColorBand::Green,
        ColorBand::Aqua,
        ColorBand::Blue,
        ColorBand::Purple,
        ColorBand::Magenta,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Red => 0,
            Self::Orange => 1,
            Self::Yellow => 2,
            Self::Green => 3,
            Self::Aqua => 4,
            Self::Blue => 5,
            Self::Purple => 6,
            Self::Magenta => 7,
        }
    }

    pub const fn center_hue_deg(self) -> f32 {
        match self {
            Self::Red => 0.0,
            Self::Orange => 30.0,
            Self::Yellow => 60.0,
            Self::Green => 120.0,
            Self::Aqua => 180.0,
            Self::Blue => 225.0,
            Self::Purple => 275.0,
            Self::Magenta => 320.0,
        }
    }

    pub const fn swatch_rgb(self) -> [f32; 3] {
        match self {
            Self::Red => [0.89, 0.22, 0.21],
            Self::Orange => [0.95, 0.55, 0.16],
            Self::Yellow => [0.93, 0.82, 0.20],
            Self::Green => [0.27, 0.74, 0.34],
            Self::Aqua => [0.18, 0.74, 0.78],
            Self::Blue => [0.25, 0.50, 0.94],
            Self::Purple => [0.56, 0.36, 0.88],
            Self::Magenta => [0.86, 0.31, 0.73],
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Aqua => "aqua",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Magenta => "magenta",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "red" => Some(Self::Red),
            "orange" => Some(Self::Orange),
            "yellow" => Some(Self::Yellow),
            "green" => Some(Self::Green),
            "aqua" | "cyan" => Some(Self::Aqua),
            "blue" => Some(Self::Blue),
            "purple" | "violet" => Some(Self::Purple),
            "magenta" | "pink" => Some(Self::Magenta),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Aqua => "Aqua",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Magenta => "Magenta",
        }
    }
}

/// Active view mode for [`ColorGradingParams`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GradingWheelView {
    #[default]
    ThreeWay,
    Shadows,
    Midtones,
    Highlights,
    Global,
}

impl GradingWheelView {
    pub const ALL: [GradingWheelView; 5] = [
        GradingWheelView::ThreeWay,
        GradingWheelView::Shadows,
        GradingWheelView::Midtones,
        GradingWheelView::Highlights,
        GradingWheelView::Global,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ThreeWay => "three_way",
            Self::Shadows => "shadows",
            Self::Midtones => "midtones",
            Self::Highlights => "highlights",
            Self::Global => "global",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "three_way" | "3way" | "all" => Some(Self::ThreeWay),
            "shadows" => Some(Self::Shadows),
            "midtones" => Some(Self::Midtones),
            "highlights" => Some(Self::Highlights),
            "global" => Some(Self::Global),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ThreeWay => "3-Way",
            Self::Shadows => "Shadows",
            Self::Midtones => "Midtones",
            Self::Highlights => "Highlights",
            Self::Global => "Global",
        }
    }
}

/// Interpolation mode for [`Lut3dParams`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LutInterpolation {
    #[default]
    Tetrahedral,
    Trilinear,
}

impl LutInterpolation {
    pub const ALL: [LutInterpolation; 2] = [
        LutInterpolation::Tetrahedral,
        LutInterpolation::Trilinear,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tetrahedral => "tetrahedral",
            Self::Trilinear => "trilinear",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "tetrahedral" => Some(Self::Tetrahedral),
            "trilinear" => Some(Self::Trilinear),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Tetrahedral => "Tetrahedral",
            Self::Trilinear => "Trilinear",
        }
    }
}

/// Aspect ratio presets for [`CropStraightenParams`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CropAspect {
    #[default]
    Free,
    Original,
    Square1x1,
    Photo3x2,
    Portrait4x5,
    Classic4x3,
    Wide16x9,
    Cinema21x9,
}

impl CropAspect {
    pub const ALL: [CropAspect; 8] = [
        CropAspect::Free,
        CropAspect::Original,
        CropAspect::Square1x1,
        CropAspect::Photo3x2,
        CropAspect::Portrait4x5,
        CropAspect::Classic4x3,
        CropAspect::Wide16x9,
        CropAspect::Cinema21x9,
    ];

    pub const fn ratio(self) -> Option<f32> {
        match self {
            Self::Free | Self::Original => None,
            Self::Square1x1 => Some(1.0),
            Self::Photo3x2 => Some(3.0 / 2.0),
            Self::Portrait4x5 => Some(4.0 / 5.0),
            Self::Classic4x3 => Some(4.0 / 3.0),
            Self::Wide16x9 => Some(16.0 / 9.0),
            Self::Cinema21x9 => Some(21.0 / 9.0),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Original => "original",
            Self::Square1x1 => "1:1",
            Self::Photo3x2 => "3:2",
            Self::Portrait4x5 => "4:5",
            Self::Classic4x3 => "4:3",
            Self::Wide16x9 => "16:9",
            Self::Cinema21x9 => "21:9",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "free" => Some(Self::Free),
            "original" => Some(Self::Original),
            "1:1" | "square" | "square_1x1" => Some(Self::Square1x1),
            "3:2" | "photo_3x2" => Some(Self::Photo3x2),
            "4:5" | "portrait_4x5" => Some(Self::Portrait4x5),
            "4:3" | "classic_4x3" => Some(Self::Classic4x3),
            "16:9" | "wide_16x9" => Some(Self::Wide16x9),
            "21:9" | "cinema_21x9" => Some(Self::Cinema21x9),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Original => "Original",
            Self::Square1x1 => "1:1",
            Self::Photo3x2 => "3:2",
            Self::Portrait4x5 => "4:5",
            Self::Classic4x3 => "4:3",
            Self::Wide16x9 => "16:9",
            Self::Cinema21x9 => "21:9",
        }
    }
}

/// Edge handling mode for [`OffsetParams`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OffsetWrapMode {
    #[default]
    WrapAround,
    RepeatEdge,
    Transparent,
}

impl OffsetWrapMode {
    pub const ALL: [OffsetWrapMode; 3] = [
        OffsetWrapMode::WrapAround,
        OffsetWrapMode::RepeatEdge,
        OffsetWrapMode::Transparent,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WrapAround => "wrap_around",
            Self::RepeatEdge => "repeat_edge",
            Self::Transparent => "transparent",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "wrap_around" | "wrap" => Some(Self::WrapAround),
            "repeat_edge" | "repeat" | "clamp" => Some(Self::RepeatEdge),
            "transparent" | "empty" => Some(Self::Transparent),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::WrapAround => "Wrap Around",
            Self::RepeatEdge => "Repeat Edge",
            Self::Transparent => "Transparent",
        }
    }
}

/// Mask generation mode for [`PhotoMaskParams`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PhotoMaskMode {
    #[default]
    LinearGradient,
    RadialGradient,
    LuminosityRange,
    ColorRange,
}

impl PhotoMaskMode {
    pub const ALL: [PhotoMaskMode; 4] = [
        PhotoMaskMode::LinearGradient,
        PhotoMaskMode::RadialGradient,
        PhotoMaskMode::LuminosityRange,
        PhotoMaskMode::ColorRange,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LinearGradient => "linear_gradient",
            Self::RadialGradient => "radial_gradient",
            Self::LuminosityRange => "luminosity_range",
            Self::ColorRange => "color_range",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "linear_gradient" | "linear" => Some(Self::LinearGradient),
            "radial_gradient" | "radial" => Some(Self::RadialGradient),
            "luminosity_range" | "luminosity" | "luma" => Some(Self::LuminosityRange),
            "color_range" | "color" => Some(Self::ColorRange),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::LinearGradient => "Linear",
            Self::RadialGradient => "Radial",
            Self::LuminosityRange => "Luma Range",
            Self::ColorRange => "Color Range",
        }
    }
}

/// Visualization mode for [`ScopesParams`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScopeMode {
    #[default]
    Histogram,
    Waveform,
    Parade,
    Vectorscope,
}

impl ScopeMode {
    pub const ALL: [ScopeMode; 4] = [
        ScopeMode::Histogram,
        ScopeMode::Waveform,
        ScopeMode::Parade,
        ScopeMode::Vectorscope,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Histogram => "histogram",
            Self::Waveform => "waveform",
            Self::Parade => "parade",
            Self::Vectorscope => "vectorscope",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "histogram" | "hist" => Some(Self::Histogram),
            "waveform" | "wave" => Some(Self::Waveform),
            "parade" | "rgb_parade" => Some(Self::Parade),
            "vectorscope" | "vector" => Some(Self::Vectorscope),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Histogram => "Histogram",
            Self::Waveform => "Waveform",
            Self::Parade => "Parade",
            Self::Vectorscope => "Vector",
        }
    }
}

// ---------------------------------------------------------------------------
// Parameter structs
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightParams {
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub strength: f32,
}

impl Default for LightParams {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            strength: 100.0,
        }
    }
}

impl LightParams {
    pub fn sanitize(&mut self) {
        self.exposure = clamp_finite(self.exposure, -5.0, 5.0, 0.0);
        self.contrast = clamp_finite(self.contrast, -100.0, 100.0, 0.0);
        self.highlights = clamp_finite(self.highlights, -100.0, 100.0, 0.0);
        self.shadows = clamp_finite(self.shadows, -100.0, 100.0, 0.0);
        self.whites = clamp_finite(self.whites, -100.0, 100.0, 0.0);
        self.blacks = clamp_finite(self.blacks, -100.0, 100.0, 0.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.exposure, hasher);
        hash_f32(self.contrast, hasher);
        hash_f32(self.highlights, hasher);
        hash_f32(self.shadows, hasher);
        hash_f32(self.whites, hasher);
        hash_f32(self.blacks, hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WhiteBalanceParams {
    pub temperature: f32,
    pub tint: f32,
    pub vibrance: f32,
    pub saturation: f32,
    pub strength: f32,
}

impl Default for WhiteBalanceParams {
    fn default() -> Self {
        Self {
            temperature: 0.0,
            tint: 0.0,
            vibrance: 0.0,
            saturation: 0.0,
            strength: 100.0,
        }
    }
}

impl WhiteBalanceParams {
    pub fn sanitize(&mut self) {
        self.temperature = clamp_finite(self.temperature, -100.0, 100.0, 0.0);
        self.tint = clamp_finite(self.tint, -100.0, 100.0, 0.0);
        self.vibrance = clamp_finite(self.vibrance, -100.0, 100.0, 0.0);
        self.saturation = clamp_finite(self.saturation, -100.0, 100.0, 0.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.temperature, hasher);
        hash_f32(self.tint, hasher);
        hash_f32(self.vibrance, hasher);
        hash_f32(self.saturation, hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresenceParams {
    pub texture: f32,
    pub clarity: f32,
    pub dehaze: f32,
    pub strength: f32,
}

impl Default for PresenceParams {
    fn default() -> Self {
        Self {
            texture: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
            strength: 100.0,
        }
    }
}

impl PresenceParams {
    pub fn sanitize(&mut self) {
        self.texture = clamp_finite(self.texture, -100.0, 100.0, 0.0);
        self.clarity = clamp_finite(self.clarity, -100.0, 100.0, 0.0);
        self.dehaze = clamp_finite(self.dehaze, -100.0, 100.0, 0.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.texture, hasher);
        hash_f32(self.clarity, hasher);
        hash_f32(self.dehaze, hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VignetteParams {
    pub amount: f32,
    pub midpoint: f32,
    pub roundness: f32,
    pub feather: f32,
    pub highlights: f32,
    pub center_x: f32,
    pub center_y: f32,
    pub strength: f32,
}

impl Default for VignetteParams {
    fn default() -> Self {
        Self {
            amount: 0.0,
            midpoint: 50.0,
            roundness: 0.0,
            feather: 50.0,
            highlights: 0.0,
            center_x: 0.5,
            center_y: 0.5,
            strength: 100.0,
        }
    }
}

impl VignetteParams {
    pub fn sanitize(&mut self) {
        self.amount = clamp_finite(self.amount, -100.0, 100.0, 0.0);
        self.midpoint = clamp_finite(self.midpoint, 0.0, 100.0, 50.0);
        self.roundness = clamp_finite(self.roundness, -100.0, 100.0, 0.0);
        self.feather = clamp_finite(self.feather, 0.0, 100.0, 50.0);
        self.highlights = clamp_finite(self.highlights, 0.0, 100.0, 0.0);
        self.center_x = clamp_finite(self.center_x, 0.0, 1.0, 0.5);
        self.center_y = clamp_finite(self.center_y, 0.0, 1.0, 0.5);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.amount, hasher);
        hash_f32(self.midpoint, hasher);
        hash_f32(self.roundness, hasher);
        hash_f32(self.feather, hasher);
        hash_f32(self.highlights, hasher);
        hash_f32(self.center_x, hasher);
        hash_f32(self.center_y, hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilmGrainParams {
    pub amount: f32,
    pub size: f32,
    pub roughness: f32,
    pub chromatic: bool,
    pub shadow_weight: f32,
    pub seed: i32,
    pub strength: f32,
}

impl Default for FilmGrainParams {
    fn default() -> Self {
        Self {
            amount: 25.0,
            size: 25.0,
            roughness: 50.0,
            chromatic: false,
            shadow_weight: 50.0,
            seed: 0,
            strength: 100.0,
        }
    }
}

impl FilmGrainParams {
    pub fn sanitize(&mut self) {
        self.amount = clamp_finite(self.amount, 0.0, 100.0, 25.0);
        self.size = clamp_finite(self.size, 1.0, 100.0, 25.0);
        self.roughness = clamp_finite(self.roughness, 0.0, 100.0, 50.0);
        self.shadow_weight = clamp_finite(self.shadow_weight, 0.0, 100.0, 50.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.amount, hasher);
        hash_f32(self.size, hasher);
        hash_f32(self.roughness, hasher);
        self.chromatic.hash(hasher);
        hash_f32(self.shadow_weight, hasher);
        self.seed.hash(hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlowParams {
    pub amount: f32,
    pub threshold: f32,
    pub radius: f32,
    pub spread: f32,
    pub halation: f32,
    pub strength: f32,
}

impl Default for GlowParams {
    fn default() -> Self {
        Self {
            amount: 30.0,
            threshold: 65.0,
            radius: 24.0,
            spread: 50.0,
            halation: 0.0,
            strength: 100.0,
        }
    }
}

impl GlowParams {
    pub fn sanitize(&mut self) {
        self.amount = clamp_finite(self.amount, 0.0, 100.0, 30.0);
        self.threshold = clamp_finite(self.threshold, 0.0, 100.0, 65.0);
        self.radius = clamp_finite(self.radius, 1.0, 100.0, 24.0);
        self.spread = clamp_finite(self.spread, 0.0, 100.0, 50.0);
        self.halation = clamp_finite(self.halation, 0.0, 100.0, 0.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.amount, hasher);
        hash_f32(self.threshold, hasher);
        hash_f32(self.radius, hasher);
        hash_f32(self.spread, hasher);
        hash_f32(self.halation, hasher);
        hash_f32(self.strength, hasher);
    }
}

/// Default identity tone curve control points.
pub fn default_curve_points() -> Vec<[f32; 2]> {
    vec![[0.0, 0.0], [1.0, 1.0]]
}

pub fn sanitize_curve_points(points: &mut Vec<[f32; 2]>) {
    points.retain(|p| p[0].is_finite() && p[1].is_finite());
    for p in points.iter_mut() {
        p[0] = p[0].clamp(0.0, 1.0);
        p[1] = p[1].clamp(0.0, 1.0);
    }
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if points.len() > 16 {
        points.truncate(16);
    }
    if points.len() < 2 {
        *points = default_curve_points();
    }
}

/// Evaluates a Fritsch-Carlson monotone cubic Hermite spline through sorted `points`.
pub fn evaluate_monotone_spline(points: &[[f32; 2]], x: f32) -> f32 {
    let n = points.len();
    if n == 0 {
        return x.clamp(0.0, 1.0);
    }
    if n == 1 {
        return points[0][1].clamp(0.0, 1.0);
    }
    if x <= points[0][0] {
        return points[0][1].clamp(0.0, 1.0);
    }
    if x >= points[n - 1][0] {
        return points[n - 1][1].clamp(0.0, 1.0);
    }
    if n == 2 {
        let dx = (points[1][0] - points[0][0]).max(1e-6);
        let t = ((x - points[0][0]) / dx).clamp(0.0, 1.0);
        return (points[0][1] + t * (points[1][1] - points[0][1])).clamp(0.0, 1.0);
    }

    let mut dxs = vec![0.0f32; n - 1];
    let mut slopes = vec![0.0f32; n - 1];
    for i in 0..(n - 1) {
        let dx = (points[i + 1][0] - points[i][0]).max(1e-6);
        dxs[i] = dx;
        slopes[i] = (points[i + 1][1] - points[i][1]) / dx;
    }

    let mut tangents = vec![0.0f32; n];
    tangents[0] = slopes[0];
    tangents[n - 1] = slopes[n - 2];
    for i in 1..(n - 1) {
        let s0 = slopes[i - 1];
        let s1 = slopes[i];
        if s0 * s1 <= 0.0 {
            tangents[i] = 0.0;
        } else {
            let w1 = 2.0 * dxs[i] + dxs[i - 1];
            let w2 = dxs[i] + 2.0 * dxs[i - 1];
            tangents[i] = (w1 + w2) / (w1 / s0 + w2 / s1);
        }
    }

    // Clamp tangents to preserve monotonicity per Fritsch-Carlson.
    for i in 0..(n - 1) {
        let s = slopes[i];
        if s.abs() < 1e-6 {
            tangents[i] = 0.0;
            tangents[i + 1] = 0.0;
        } else {
            let a = tangents[i] / s;
            let b = tangents[i + 1] / s;
            let mag = a * a + b * b;
            if mag > 9.0 {
                let tau = 3.0 / mag.sqrt();
                tangents[i] = tau * a * s;
                tangents[i + 1] = tau * b * s;
            }
        }
    }

    // Locate segment.
    let mut seg = n - 2;
    for i in 0..(n - 1) {
        if x < points[i + 1][0] {
            seg = i;
            break;
        }
    }
    let h = dxs[seg];
    let t = ((x - points[seg][0]) / h).clamp(0.0, 1.0);
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    (h00 * points[seg][1]
        + h10 * h * tangents[seg]
        + h01 * points[seg + 1][1]
        + h11 * h * tangents[seg + 1])
        .clamp(0.0, 1.0)
}

pub fn build_curve_lut(points: &[[f32; 2]], len: usize) -> Vec<f32> {
    let len = len.max(2);
    let denom = (len - 1) as f32;
    (0..len)
        .map(|i| evaluate_monotone_spline(points, i as f32 / denom))
        .collect()
}

pub fn is_identity_curve(points: &[[f32; 2]]) -> bool {
    if points.len() != 2 {
        return false;
    }
    (points[0][0] - 0.0).abs() <= 1e-4
        && (points[0][1] - 0.0).abs() <= 1e-4
        && (points[1][0] - 1.0).abs() <= 1e-4
        && (points[1][1] - 1.0).abs() <= 1e-4
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToneCurveParams {
    /// UI-only active channel tab; excluded from evaluation cache hashing.
    pub active_channel: CurveChannel,
    pub master: Vec<[f32; 2]>,
    pub red: Vec<[f32; 2]>,
    pub green: Vec<[f32; 2]>,
    pub blue: Vec<[f32; 2]>,
    pub luma: Vec<[f32; 2]>,
    pub strength: f32,
}

impl Default for ToneCurveParams {
    fn default() -> Self {
        Self {
            active_channel: CurveChannel::Master,
            master: default_curve_points(),
            red: default_curve_points(),
            green: default_curve_points(),
            blue: default_curve_points(),
            luma: default_curve_points(),
            strength: 100.0,
        }
    }
}

impl ToneCurveParams {
    pub fn channel_points(&self, ch: CurveChannel) -> &[[f32; 2]] {
        match ch {
            CurveChannel::Master => &self.master,
            CurveChannel::Red => &self.red,
            CurveChannel::Green => &self.green,
            CurveChannel::Blue => &self.blue,
            CurveChannel::Luma => &self.luma,
        }
    }

    pub fn channel_points_mut(&mut self, ch: CurveChannel) -> &mut Vec<[f32; 2]> {
        match ch {
            CurveChannel::Master => &mut self.master,
            CurveChannel::Red => &mut self.red,
            CurveChannel::Green => &mut self.green,
            CurveChannel::Blue => &mut self.blue,
            CurveChannel::Luma => &mut self.luma,
        }
    }

    pub fn is_identity(&self) -> bool {
        is_identity_curve(&self.master)
            && is_identity_curve(&self.red)
            && is_identity_curve(&self.green)
            && is_identity_curve(&self.blue)
            && is_identity_curve(&self.luma)
    }

    pub fn sanitize(&mut self) {
        sanitize_curve_points(&mut self.master);
        sanitize_curve_points(&mut self.red);
        sanitize_curve_points(&mut self.green);
        sanitize_curve_points(&mut self.blue);
        sanitize_curve_points(&mut self.luma);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    /// Excludes UI-only `active_channel` so switching tabs does not re-evaluate pixels.
    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        for curve in [&self.master, &self.red, &self.green, &self.blue, &self.luma] {
            curve.len().hash(hasher);
            for p in curve {
                hash_f32(p[0], hasher);
                hash_f32(p[1], hasher);
            }
        }
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorBandAdjust {
    pub hue: f32,
    pub saturation: f32,
    pub luminance: f32,
}

impl ColorBandAdjust {
    pub fn is_zero(self) -> bool {
        self.hue.abs() <= 1e-4 && self.saturation.abs() <= 1e-4 && self.luminance.abs() <= 1e-4
    }

    pub fn sanitize(&mut self) {
        self.hue = clamp_finite(self.hue, -100.0, 100.0, 0.0);
        self.saturation = clamp_finite(self.saturation, -100.0, 100.0, 0.0);
        self.luminance = clamp_finite(self.luminance, -100.0, 100.0, 0.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorMixerParams {
    /// UI-only active band selection; excluded from evaluation cache hashing.
    pub active_band: ColorBand,
    pub bands: [ColorBandAdjust; 8],
    pub strength: f32,
}

impl Default for ColorMixerParams {
    fn default() -> Self {
        Self {
            active_band: ColorBand::Red,
            bands: [ColorBandAdjust::default(); 8],
            strength: 100.0,
        }
    }
}

impl ColorMixerParams {
    pub fn is_identity(&self) -> bool {
        self.bands.iter().all(|b| b.is_zero())
    }

    pub fn sanitize(&mut self) {
        for b in &mut self.bands {
            b.sanitize();
        }
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    /// Excludes UI-only `active_band` so switching bands does not re-evaluate pixels.
    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        for b in &self.bands {
            hash_f32(b.hue, hasher);
            hash_f32(b.saturation, hasher);
            hash_f32(b.luminance, hasher);
        }
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorWheelAdjust {
    pub hue: f32,
    pub saturation: f32,
    pub luminance: f32,
    pub enabled: bool,
}

impl Default for ColorWheelAdjust {
    fn default() -> Self {
        Self {
            hue: 0.0,
            saturation: 0.0,
            luminance: 0.0,
            enabled: true,
        }
    }
}

impl ColorWheelAdjust {
    pub fn is_zero(self) -> bool {
        !self.enabled || (self.saturation.abs() <= 1e-4 && self.luminance.abs() <= 1e-4)
    }

    pub fn sanitize(&mut self) {
        self.hue = if self.hue.is_finite() {
            self.hue.rem_euclid(360.0)
        } else {
            0.0
        };
        self.saturation = clamp_finite(self.saturation, 0.0, 100.0, 0.0);
        self.luminance = clamp_finite(self.luminance, -100.0, 100.0, 0.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorGradingParams {
    /// UI-only active wheel tab; excluded from evaluation cache hashing.
    pub view_mode: GradingWheelView,
    pub shadows: ColorWheelAdjust,
    pub midtones: ColorWheelAdjust,
    pub highlights: ColorWheelAdjust,
    pub global: ColorWheelAdjust,
    pub blending: f32,
    pub balance: f32,
    pub strength: f32,
}

impl Default for ColorGradingParams {
    fn default() -> Self {
        Self {
            view_mode: GradingWheelView::ThreeWay,
            shadows: ColorWheelAdjust::default(),
            midtones: ColorWheelAdjust::default(),
            highlights: ColorWheelAdjust::default(),
            global: ColorWheelAdjust::default(),
            blending: 50.0,
            balance: 0.0,
            strength: 100.0,
        }
    }
}

impl ColorGradingParams {
    pub fn is_identity(&self) -> bool {
        self.shadows.is_zero()
            && self.midtones.is_zero()
            && self.highlights.is_zero()
            && self.global.is_zero()
    }

    pub fn sanitize(&mut self) {
        self.shadows.sanitize();
        self.midtones.sanitize();
        self.highlights.sanitize();
        self.global.sanitize();
        self.blending = clamp_finite(self.blending, 0.0, 100.0, 50.0);
        self.balance = clamp_finite(self.balance, -100.0, 100.0, 0.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    /// Excludes UI-only `view_mode` so switching wheel tabs does not re-evaluate pixels.
    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        for w in [self.shadows, self.midtones, self.highlights, self.global] {
            hash_f32(w.hue, hasher);
            hash_f32(w.saturation, hasher);
            hash_f32(w.luminance, hasher);
            w.enabled.hash(hasher);
        }
        hash_f32(self.blending, hasher);
        hash_f32(self.balance, hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SharpenParams {
    pub amount: f32,
    pub radius: f32,
    pub detail: f32,
    pub masking: f32,
    pub strength: f32,
}

impl Default for SharpenParams {
    fn default() -> Self {
        Self {
            amount: 40.0,
            radius: 1.2,
            detail: 25.0,
            masking: 0.0,
            strength: 100.0,
        }
    }
}

impl SharpenParams {
    pub fn sanitize(&mut self) {
        self.amount = clamp_finite(self.amount, 0.0, 150.0, 40.0);
        self.radius = clamp_finite(self.radius, 0.5, 5.0, 1.2);
        self.detail = clamp_finite(self.detail, 0.0, 100.0, 25.0);
        self.masking = clamp_finite(self.masking, 0.0, 100.0, 0.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.amount, hasher);
        hash_f32(self.radius, hasher);
        hash_f32(self.detail, hasher);
        hash_f32(self.masking, hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DenoiseParams {
    pub luminance: f32,
    pub color: f32,
    pub detail: f32,
    pub strength: f32,
}

impl Default for DenoiseParams {
    fn default() -> Self {
        Self {
            luminance: 25.0,
            color: 35.0,
            detail: 50.0,
            strength: 100.0,
        }
    }
}

impl DenoiseParams {
    pub fn sanitize(&mut self) {
        self.luminance = clamp_finite(self.luminance, 0.0, 100.0, 25.0);
        self.color = clamp_finite(self.color, 0.0, 100.0, 35.0);
        self.detail = clamp_finite(self.detail, 0.0, 100.0, 50.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.luminance, hasher);
        hash_f32(self.color, hasher);
        hash_f32(self.detail, hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lut3dParams {
    pub path: String,
    pub intensity: f32,
    pub interpolation: LutInterpolation,
    pub strength: f32,
}

impl Default for Lut3dParams {
    fn default() -> Self {
        Self {
            path: String::new(),
            intensity: 100.0,
            interpolation: LutInterpolation::Tetrahedral,
            strength: 100.0,
        }
    }
}

impl Lut3dParams {
    pub fn sanitize(&mut self) {
        self.intensity = clamp_finite(self.intensity, 0.0, 100.0, 100.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        self.path.hash(hasher);
        hash_f32(self.intensity, hasher);
        self.interpolation.hash(hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropStraightenParams {
    pub aspect: CropAspect,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub straighten: f32,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Default for CropStraightenParams {
    fn default() -> Self {
        Self {
            aspect: CropAspect::Free,
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
            straighten: 0.0,
            flip_h: false,
            flip_v: false,
        }
    }
}

impl CropStraightenParams {
    pub fn sanitize(&mut self) {
        self.left = clamp_finite(self.left, 0.0, 0.99, 0.0);
        self.top = clamp_finite(self.top, 0.0, 0.99, 0.0);
        self.right = clamp_finite(self.right, (self.left + 0.01).min(1.0), 1.0, 1.0);
        self.bottom = clamp_finite(self.bottom, (self.top + 0.01).min(1.0), 1.0, 1.0);
        self.straighten = clamp_finite(self.straighten, -45.0, 45.0, 0.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        self.aspect.hash(hasher);
        hash_f32(self.left, hasher);
        hash_f32(self.top, hasher);
        hash_f32(self.right, hasher);
        hash_f32(self.bottom, hasher);
        hash_f32(self.straighten, hasher);
        self.flip_h.hash(hasher);
        self.flip_v.hash(hasher);
    }

    /// Computes output pixel dimensions for an input image of size `(src_w, src_h)`.
    pub fn output_dims(&self, src_w: u32, src_h: u32) -> (u32, u32) {
        let sw = src_w.max(1) as f32;
        let sh = src_h.max(1) as f32;
        let mut cw = (self.right - self.left).clamp(0.01, 1.0) * sw;
        let mut ch = (self.bottom - self.top).clamp(0.01, 1.0) * sh;

        let target_ratio = match self.aspect {
            CropAspect::Free => None,
            CropAspect::Original => Some(sw / sh),
            other => other.ratio(),
        };
        if let Some(ratio) = target_ratio {
            if cw / ch > ratio {
                cw = ch * ratio;
            } else {
                ch = cw / ratio;
            }
        }

        if self.straighten.abs() > 1e-3 {
            let theta = self.straighten.to_radians().abs();
            let sin_t = theta.sin();
            let cos_t = theta.cos();
            let k_w = cw / (cw * cos_t + ch * sin_t).max(1e-4);
            let k_h = ch / (cw * sin_t + ch * cos_t).max(1e-4);
            let scale = k_w.min(k_h).clamp(0.05, 1.0);
            cw *= scale;
            ch *= scale;
        }

        (
            cw.round().clamp(1.0, 16_384.0) as u32,
            ch.round().clamp(1.0, 16_384.0) as u32,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LensCorrectionParams {
    pub distortion: f32,
    pub chromatic_aberration: f32,
    pub defringe_purple: f32,
    pub vertical: f32,
    pub horizontal: f32,
    pub auto_crop: bool,
}

impl Default for LensCorrectionParams {
    fn default() -> Self {
        Self {
            distortion: 0.0,
            chromatic_aberration: 0.0,
            defringe_purple: 0.0,
            vertical: 0.0,
            horizontal: 0.0,
            auto_crop: true,
        }
    }
}

impl LensCorrectionParams {
    pub fn sanitize(&mut self) {
        self.distortion = clamp_finite(self.distortion, -100.0, 100.0, 0.0);
        self.chromatic_aberration = clamp_finite(self.chromatic_aberration, -100.0, 100.0, 0.0);
        self.defringe_purple = clamp_finite(self.defringe_purple, 0.0, 100.0, 0.0);
        self.vertical = clamp_finite(self.vertical, -100.0, 100.0, 0.0);
        self.horizontal = clamp_finite(self.horizontal, -100.0, 100.0, 0.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.distortion, hasher);
        hash_f32(self.chromatic_aberration, hasher);
        hash_f32(self.defringe_purple, hasher);
        hash_f32(self.vertical, hasher);
        hash_f32(self.horizontal, hasher);
        self.auto_crop.hash(hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetParams {
    pub offset_x: f32,
    pub offset_y: f32,
    pub wrap_mode: OffsetWrapMode,
}

impl Default for OffsetParams {
    fn default() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 0.0,
            wrap_mode: OffsetWrapMode::WrapAround,
        }
    }
}

impl OffsetParams {
    pub fn sanitize(&mut self) {
        self.offset_x = clamp_finite(self.offset_x, -4096.0, 4096.0, 0.0);
        self.offset_y = clamp_finite(self.offset_y, -4096.0, 4096.0, 0.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.offset_x, hasher);
        hash_f32(self.offset_y, hasher);
        self.wrap_mode.hash(hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhotoMaskParams {
    pub mode: PhotoMaskMode,
    pub start_x: f32,
    pub start_y: f32,
    pub end_x: f32,
    pub end_y: f32,
    pub center_x: f32,
    pub center_y: f32,
    pub radius_x: f32,
    pub radius_y: f32,
    pub feather: f32,
    pub range_min: f32,
    pub range_max: f32,
    pub falloff: f32,
    pub target_r: f32,
    pub target_g: f32,
    pub target_b: f32,
    pub tolerance: f32,
    pub softness: f32,
    pub invert: bool,
}

impl Default for PhotoMaskParams {
    fn default() -> Self {
        Self {
            mode: PhotoMaskMode::LinearGradient,
            start_x: 0.5,
            start_y: 0.0,
            end_x: 0.5,
            end_y: 1.0,
            center_x: 0.5,
            center_y: 0.5,
            radius_x: 0.35,
            radius_y: 0.35,
            feather: 50.0,
            range_min: 0.3,
            range_max: 0.8,
            falloff: 20.0,
            target_r: 1.0,
            target_g: 0.2,
            target_b: 0.2,
            tolerance: 25.0,
            softness: 25.0,
            invert: false,
        }
    }
}

impl PhotoMaskParams {
    pub fn sanitize(&mut self) {
        self.start_x = clamp_finite(self.start_x, 0.0, 1.0, 0.5);
        self.start_y = clamp_finite(self.start_y, 0.0, 1.0, 0.0);
        self.end_x = clamp_finite(self.end_x, 0.0, 1.0, 0.5);
        self.end_y = clamp_finite(self.end_y, 0.0, 1.0, 1.0);
        self.center_x = clamp_finite(self.center_x, 0.0, 1.0, 0.5);
        self.center_y = clamp_finite(self.center_y, 0.0, 1.0, 0.5);
        self.radius_x = clamp_finite(self.radius_x, 0.01, 2.0, 0.35);
        self.radius_y = clamp_finite(self.radius_y, 0.01, 2.0, 0.35);
        self.feather = clamp_finite(self.feather, 0.0, 100.0, 50.0);
        self.range_min = clamp_finite(self.range_min, 0.0, 1.0, 0.3);
        self.range_max = clamp_finite(self.range_max, 0.0, 1.0, 0.8);
        if self.range_max < self.range_min {
            std::mem::swap(&mut self.range_min, &mut self.range_max);
        }
        self.falloff = clamp_finite(self.falloff, 0.0, 100.0, 20.0);
        self.target_r = clamp_finite(self.target_r, 0.0, 1.0, 1.0);
        self.target_g = clamp_finite(self.target_g, 0.0, 1.0, 0.2);
        self.target_b = clamp_finite(self.target_b, 0.0, 1.0, 0.2);
        self.tolerance = clamp_finite(self.tolerance, 0.0, 100.0, 25.0);
        self.softness = clamp_finite(self.softness, 0.0, 100.0, 25.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        self.mode.hash(hasher);
        hash_f32(self.start_x, hasher);
        hash_f32(self.start_y, hasher);
        hash_f32(self.end_x, hasher);
        hash_f32(self.end_y, hasher);
        hash_f32(self.center_x, hasher);
        hash_f32(self.center_y, hasher);
        hash_f32(self.radius_x, hasher);
        hash_f32(self.radius_y, hasher);
        hash_f32(self.feather, hasher);
        hash_f32(self.range_min, hasher);
        hash_f32(self.range_max, hasher);
        hash_f32(self.falloff, hasher);
        hash_f32(self.target_r, hasher);
        hash_f32(self.target_g, hasher);
        hash_f32(self.target_b, hasher);
        hash_f32(self.tolerance, hasher);
        hash_f32(self.softness, hasher);
        self.invert.hash(hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlackAndWhiteParams {
    pub red: f32,
    pub orange: f32,
    pub yellow: f32,
    pub green: f32,
    pub aqua: f32,
    pub blue: f32,
    pub purple: f32,
    pub magenta: f32,
    pub tint_amount: f32,
    pub tint_hue: f32,
    pub strength: f32,
}

impl Default for BlackAndWhiteParams {
    fn default() -> Self {
        Self {
            red: 0.0,
            orange: 0.0,
            yellow: 0.0,
            green: 0.0,
            aqua: 0.0,
            blue: 0.0,
            purple: 0.0,
            magenta: 0.0,
            tint_amount: 0.0,
            tint_hue: 38.0,
            strength: 100.0,
        }
    }
}

impl BlackAndWhiteParams {
    pub fn band_values(&self) -> [f32; 8] {
        [
            self.red,
            self.orange,
            self.yellow,
            self.green,
            self.aqua,
            self.blue,
            self.purple,
            self.magenta,
        ]
    }

    pub fn sanitize(&mut self) {
        self.red = clamp_finite(self.red, -200.0, 200.0, 0.0);
        self.orange = clamp_finite(self.orange, -200.0, 200.0, 0.0);
        self.yellow = clamp_finite(self.yellow, -200.0, 200.0, 0.0);
        self.green = clamp_finite(self.green, -200.0, 200.0, 0.0);
        self.aqua = clamp_finite(self.aqua, -200.0, 200.0, 0.0);
        self.blue = clamp_finite(self.blue, -200.0, 200.0, 0.0);
        self.purple = clamp_finite(self.purple, -200.0, 200.0, 0.0);
        self.magenta = clamp_finite(self.magenta, -200.0, 200.0, 0.0);
        self.tint_amount = clamp_finite(self.tint_amount, 0.0, 100.0, 0.0);
        self.tint_hue = wrap_hue_degrees(self.tint_hue, 38.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        for v in self.band_values() {
            hash_f32(v, hasher);
        }
        hash_f32(self.tint_amount, hasher);
        hash_f32(self.tint_hue, hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorCalibrationParams {
    pub shadow_tint: f32,
    pub red_hue: f32,
    pub red_sat: f32,
    pub green_hue: f32,
    pub green_sat: f32,
    pub blue_hue: f32,
    pub blue_sat: f32,
    pub strength: f32,
}

impl Default for ColorCalibrationParams {
    fn default() -> Self {
        Self {
            shadow_tint: 0.0,
            red_hue: 0.0,
            red_sat: 0.0,
            green_hue: 0.0,
            green_sat: 0.0,
            blue_hue: 0.0,
            blue_sat: 0.0,
            strength: 100.0,
        }
    }
}

impl ColorCalibrationParams {
    pub fn sanitize(&mut self) {
        self.shadow_tint = clamp_finite(self.shadow_tint, -100.0, 100.0, 0.0);
        self.red_hue = clamp_finite(self.red_hue, -100.0, 100.0, 0.0);
        self.red_sat = clamp_finite(self.red_sat, -100.0, 100.0, 0.0);
        self.green_hue = clamp_finite(self.green_hue, -100.0, 100.0, 0.0);
        self.green_sat = clamp_finite(self.green_sat, -100.0, 100.0, 0.0);
        self.blue_hue = clamp_finite(self.blue_hue, -100.0, 100.0, 0.0);
        self.blue_sat = clamp_finite(self.blue_sat, -100.0, 100.0, 0.0);
        self.strength = clamp_finite(self.strength, 0.0, 100.0, 100.0);
    }

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        hash_f32(self.shadow_tint, hasher);
        hash_f32(self.red_hue, hasher);
        hash_f32(self.red_sat, hasher);
        hash_f32(self.green_hue, hasher);
        hash_f32(self.green_sat, hasher);
        hash_f32(self.blue_hue, hasher);
        hash_f32(self.blue_sat, hasher);
        hash_f32(self.strength, hasher);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScopesParams {
    pub mode: ScopeMode,
}

impl ScopesParams {
    pub fn sanitize(&mut self) {}

    pub fn hash_eval(&self, hasher: &mut impl Hasher) {
        self.mode.hash(hasher);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monotone_spline_is_identity_and_never_overshoots() {
        let id = default_curve_points();
        for i in 0..=10 {
            let x = i as f32 / 10.0;
            let y = evaluate_monotone_spline(&id, x);
            assert!((y - x).abs() < 1e-5);
        }

        // Steep S-curve stays bounded within [0, 1] and monotonic where control points rise.
        let pts = [[0.0, 0.0], [0.25, 0.05], [0.75, 0.95], [1.0, 1.0]];
        let lut = build_curve_lut(&pts, 256);
        assert_eq!(lut.len(), 256);
        for w in lut.windows(2) {
            assert!(w[1] + 1e-5 >= w[0]);
            assert!((0.0..=1.0).contains(&w[0]));
        }
    }

    #[test]
    fn crop_output_dims_respects_aspect_and_straighten() {
        let mut p = CropStraightenParams::default();
        assert_eq!(p.output_dims(1000, 500), (1000, 500));
        p.aspect = CropAspect::Square1x1;
        assert_eq!(p.output_dims(1000, 500), (500, 500));
        p.straighten = 15.0;
        let (w, h) = p.output_dims(1000, 500);
        assert!(w < 500 && h < 500 && w == h);
    }

    #[test]
    fn black_and_white_tint_hue_keeps_slider_max() {
        let mut p = BlackAndWhiteParams {
            tint_hue: 360.0,
            ..BlackAndWhiteParams::default()
        };
        p.sanitize();
        assert_eq!(p.tint_hue, 360.0);

        p.tint_hue = 0.0;
        p.sanitize();
        assert_eq!(p.tint_hue, 0.0);

        p.tint_hue = 361.0;
        p.sanitize();
        assert!((p.tint_hue - 1.0).abs() < 1e-5);

        p.tint_hue = -10.0;
        p.sanitize();
        assert!((p.tint_hue - 350.0).abs() < 1e-5);

        p.tint_hue = f32::NAN;
        p.sanitize();
        assert_eq!(p.tint_hue, 38.0);
    }
}
