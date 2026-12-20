//! Blender-faithful `ColorBand` (Color Ramp) data model and evaluator.
//!
//! Ported from Blender's `DNA_colorband_types.h`, `blenkernel/intern/colorband.cc`
//! (`BKE_colorband_evaluate` / `colorband_hue_interp`), and `blenkernel/intern/key.cc`
//! (`key_curve_position_weights`).

use std::hash::{Hash, Hasher};

pub const MIN_COLOR_RAMP_STOPS: usize = 1;
/// Matches Blender's `MAXCOLORBAND`.
pub const MAX_COLOR_RAMP_STOPS: usize = 32;
pub const DEFAULT_COLOR_RAMP_FACTOR: f32 = 0.5;

fn clamp_unit(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

fn approx_f32(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-6
}

fn channel_u8(value: f32) -> u8 {
    if !value.is_finite() {
        return 0;
    }
    (value.clamp(0.0, 1.0) * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Color interpolation space for [`ColorRampParams`] (`eColorBand_ColorMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorRampColorMode {
    #[default]
    Rgb,
    Hsv,
    Hsl,
}

impl ColorRampColorMode {
    pub const ALL: [ColorRampColorMode; 3] = [
        ColorRampColorMode::Rgb,
        ColorRampColorMode::Hsv,
        ColorRampColorMode::Hsl,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rgb => "rgb",
            Self::Hsv => "hsv",
            Self::Hsl => "hsl",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "rgb" => Some(Self::Rgb),
            "hsv" => Some(Self::Hsv),
            "hsl" => Some(Self::Hsl),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Hsv => "HSV",
            Self::Hsl => "HSL",
        }
    }
}

/// Segment interpolation curve for [`ColorRampParams`] when in RGB mode (`eColorBand_Interp`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorRampInterpolation {
    Ease,
    Cardinal,
    #[default]
    Linear,
    BSpline,
    Constant,
}

impl ColorRampInterpolation {
    pub const ALL: [ColorRampInterpolation; 5] = [
        ColorRampInterpolation::Ease,
        ColorRampInterpolation::Cardinal,
        ColorRampInterpolation::Linear,
        ColorRampInterpolation::BSpline,
        ColorRampInterpolation::Constant,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ease => "ease",
            Self::Cardinal => "cardinal",
            Self::Linear => "linear",
            Self::BSpline => "b_spline",
            Self::Constant => "constant",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "ease" => Some(Self::Ease),
            "cardinal" => Some(Self::Cardinal),
            "linear" => Some(Self::Linear),
            "b_spline" | "bspline" | "b-spline" => Some(Self::BSpline),
            "constant" => Some(Self::Constant),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ease => "Ease",
            Self::Cardinal => "Cardinal",
            Self::Linear => "Linear",
            Self::BSpline => "B-Spline",
            Self::Constant => "Constant",
        }
    }
}

/// Hue travel direction for [`ColorRampParams`] in HSV/HSL modes (`eColorBand_HueInterp`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorRampHueInterpolation {
    #[default]
    Near,
    Far,
    Clockwise,
    CounterClockwise,
}

impl ColorRampHueInterpolation {
    pub const ALL: [ColorRampHueInterpolation; 4] = [
        ColorRampHueInterpolation::Near,
        ColorRampHueInterpolation::Far,
        ColorRampHueInterpolation::Clockwise,
        ColorRampHueInterpolation::CounterClockwise,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Near => "near",
            Self::Far => "far",
            Self::Clockwise => "clockwise",
            Self::CounterClockwise => "counter_clockwise",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "near" => Some(Self::Near),
            "far" => Some(Self::Far),
            "clockwise" | "cw" => Some(Self::Clockwise),
            "counter_clockwise" | "ccw" | "counter-clockwise" => Some(Self::CounterClockwise),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Near => "Near",
            Self::Far => "Far",
            Self::Clockwise => "Clockwise",
            Self::CounterClockwise => "Counter-Clockwise",
        }
    }
}

/// One stop on a [`ColorRampParams`] (`CBData`). All fields are normalized `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorRampStop {
    pub position: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl ColorRampStop {
    pub fn new(position: f32, r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            position,
            r,
            g,
            b,
            a,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            position: clamp_unit(self.position, 0.0),
            r: clamp_unit(self.r, 0.0),
            g: clamp_unit(self.g, 0.0),
            b: clamp_unit(self.b, 0.0),
            a: clamp_unit(self.a, 1.0),
        }
    }

    pub fn approx_eq(self, other: Self) -> bool {
        approx_f32(self.position, other.position)
            && approx_f32(self.r, other.r)
            && approx_f32(self.g, other.g)
            && approx_f32(self.b, other.b)
            && approx_f32(self.a, other.a)
    }

    fn rgba(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// Parameters for `NodeKind::ColorRamp` (Blender `ColorBand`).
#[derive(Clone, Debug, PartialEq)]
pub struct ColorRampParams {
    pub color_mode: ColorRampColorMode,
    pub interpolation: ColorRampInterpolation,
    pub hue_interpolation: ColorRampHueInterpolation,
    pub factor: f32,
    pub stops: Vec<ColorRampStop>,
}

impl Default for ColorRampParams {
    /// Matches Blender's `BKE_colorband_init(coba, true)`: black at `0.0`, white at `1.0`.
    fn default() -> Self {
        Self {
            color_mode: ColorRampColorMode::Rgb,
            interpolation: ColorRampInterpolation::Linear,
            hue_interpolation: ColorRampHueInterpolation::Near,
            factor: DEFAULT_COLOR_RAMP_FACTOR,
            stops: vec![
                ColorRampStop::new(0.0, 0.0, 0.0, 0.0, 1.0),
                ColorRampStop::new(1.0, 1.0, 1.0, 1.0, 1.0),
            ],
        }
    }
}

impl ColorRampParams {
    pub fn sanitize(&mut self) {
        self.factor = clamp_unit(self.factor, DEFAULT_COLOR_RAMP_FACTOR);
        let mut stops: Vec<ColorRampStop> = self
            .stops
            .iter()
            .take(MAX_COLOR_RAMP_STOPS)
            .copied()
            .map(ColorRampStop::sanitized)
            .collect();
        if stops.is_empty() {
            stops = Self::default().stops;
        }
        stops.sort_by(|a, b| a.position.total_cmp(&b.position));
        self.stops = stops;
    }

    pub fn approx_eq(&self, other: &Self) -> bool {
        self.color_mode == other.color_mode
            && self.interpolation == other.interpolation
            && self.hue_interpolation == other.hue_interpolation
            && approx_f32(self.factor, other.factor)
            && self.stops.len() == other.stops.len()
            && self
                .stops
                .iter()
                .zip(&other.stops)
                .all(|(a, b)| a.approx_eq(*b))
    }

    pub fn hash_bits<H: Hasher>(&self, state: &mut H) {
        self.color_mode.hash(state);
        self.interpolation.hash(state);
        self.hue_interpolation.hash(state);
        self.factor.to_bits().hash(state);
        self.stops.len().hash(state);
        for stop in &self.stops {
            stop.position.to_bits().hash(state);
            stop.r.to_bits().hash(state);
            stop.g.to_bits().hash(state);
            stop.b.to_bits().hash(state);
            stop.a.to_bits().hash(state);
        }
    }

    /// Evaluates the color ramp at `input` (`0.0..=1.0`), matching Blender's `BKE_colorband_evaluate`.
    pub fn evaluate(&self, input: f32) -> [f32; 4] {
        let stops = &self.stops;
        if stops.is_empty() {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let input = if input.is_finite() { input } else { 0.0 };
        let interp = if self.color_mode == ColorRampColorMode::Rgb {
            self.interpolation
        } else {
            ColorRampInterpolation::Linear
        };
        let tot = stops.len();

        if tot == 1 {
            return stops[0].rgba();
        }
        if input <= stops[0].position
            && matches!(
                interp,
                ColorRampInterpolation::Linear
                    | ColorRampInterpolation::Ease
                    | ColorRampInterpolation::Constant
            )
        {
            return stops[0].rgba();
        }

        // First stop with `pos > input`.
        let mut a = tot;
        for (i, stop) in stops.iter().enumerate() {
            if stop.position > input {
                a = i;
                break;
            }
        }

        let (cbd2, cbd1) = if a == tot {
            let last = stops[tot - 1];
            (
                last,
                ColorRampStop {
                    position: 1.0,
                    ..last
                },
            )
        } else if a == 0 {
            let first = stops[0];
            (
                ColorRampStop {
                    position: 0.0,
                    ..first
                },
                first,
            )
        } else {
            (stops[a - 1], stops[a])
        };

        if a == tot
            && matches!(
                interp,
                ColorRampInterpolation::Linear
                    | ColorRampInterpolation::Ease
                    | ColorRampInterpolation::Constant
            )
        {
            return cbd2.rgba();
        }
        if interp == ColorRampInterpolation::Constant {
            return cbd2.rgba();
        }

        let mut fac = if (cbd2.position - cbd1.position).abs() > 0.0 {
            (input - cbd1.position) / (cbd2.position - cbd1.position)
        } else if a != tot {
            0.0
        } else {
            1.0
        };

        if matches!(
            interp,
            ColorRampInterpolation::BSpline | ColorRampInterpolation::Cardinal
        ) {
            // Interpolate from right to left: `3 2 1 0`.
            let cbd0 = if a >= tot - 1 { cbd1 } else { stops[a + 1] };
            let cbd3 = if a < 2 { cbd2 } else { stops[a - 2] };
            fac = fac.clamp(0.0, 1.0);
            let t = key_curve_position_weights(fac, interp);
            return [
                (t[3] * cbd3.r + t[2] * cbd2.r + t[1] * cbd1.r + t[0] * cbd0.r).clamp(0.0, 1.0),
                (t[3] * cbd3.g + t[2] * cbd2.g + t[1] * cbd1.g + t[0] * cbd0.g).clamp(0.0, 1.0),
                (t[3] * cbd3.b + t[2] * cbd2.b + t[1] * cbd1.b + t[0] * cbd0.b).clamp(0.0, 1.0),
                (t[3] * cbd3.a + t[2] * cbd2.a + t[1] * cbd1.a + t[0] * cbd0.a).clamp(0.0, 1.0),
            ];
        }

        if interp == ColorRampInterpolation::Ease {
            let fac2 = fac * fac;
            fac = 3.0 * fac2 - 2.0 * fac2 * fac;
        }
        let mfac = 1.0 - fac;

        match self.color_mode {
            ColorRampColorMode::Hsv => {
                let col1 = rgb_to_hsv(cbd1.r, cbd1.g, cbd1.b);
                let col2 = rgb_to_hsv(cbd2.r, cbd2.g, cbd2.b);
                let h = colorband_hue_interp(self.hue_interpolation, mfac, fac, col1[0], col2[0]);
                let s = mfac * col1[1] + fac * col2[1];
                let v = mfac * col1[2] + fac * col2[2];
                let alpha = mfac * cbd1.a + fac * cbd2.a;
                let [r, g, b] = hsv_to_rgb(h, s, v);
                [r, g, b, alpha.clamp(0.0, 1.0)]
            }
            ColorRampColorMode::Hsl => {
                let col1 = rgb_to_hsl(cbd1.r, cbd1.g, cbd1.b);
                let col2 = rgb_to_hsl(cbd2.r, cbd2.g, cbd2.b);
                let h = colorband_hue_interp(self.hue_interpolation, mfac, fac, col1[0], col2[0]);
                let s = mfac * col1[1] + fac * col2[1];
                let l = mfac * col1[2] + fac * col2[2];
                let alpha = mfac * cbd1.a + fac * cbd2.a;
                let [r, g, b] = hsl_to_rgb(h, s, l);
                [r, g, b, alpha.clamp(0.0, 1.0)]
            }
            ColorRampColorMode::Rgb => [
                (mfac * cbd1.r + fac * cbd2.r).clamp(0.0, 1.0),
                (mfac * cbd1.g + fac * cbd2.g).clamp(0.0, 1.0),
                (mfac * cbd1.b + fac * cbd2.b).clamp(0.0, 1.0),
                (mfac * cbd1.a + fac * cbd2.a).clamp(0.0, 1.0),
            ],
        }
    }

    pub fn evaluate_rgba8(&self, input: f32) -> [u8; 4] {
        let [r, g, b, a] = self.evaluate(input);
        [channel_u8(r), channel_u8(g), channel_u8(b), channel_u8(a)]
    }

    /// Inserts a new stop at `position` with the currently evaluated color (`BKE_colorband_element_add`).
    /// Returns the sorted index of the newly inserted stop, or `None` when at [`MAX_COLOR_RAMP_STOPS`].
    pub fn add_stop(&mut self, position: f32) -> Option<usize> {
        if self.stops.len() >= MAX_COLOR_RAMP_STOPS {
            return None;
        }
        let pos = clamp_unit(position, 0.5);
        let [r, g, b, a] = self.evaluate(pos);
        let inserted = self.stops.len();
        self.stops.push(ColorRampStop::new(pos, r, g, b, a));
        Some(self.sort_tracking(inserted))
    }

    /// Inserts a stop at the midpoint after `active` (matching Blender's `+` button).
    pub fn add_stop_after(&mut self, active: usize) -> Option<usize> {
        let pos = if self.stops.len() <= 1 {
            0.5
        } else {
            let idx = active.min(self.stops.len() - 1);
            if idx + 1 < self.stops.len() {
                (self.stops[idx].position + self.stops[idx + 1].position) * 0.5
            } else {
                (self.stops[idx - 1].position + self.stops[idx].position) * 0.5
            }
        };
        self.add_stop(pos)
    }

    /// Removes stop `index` if at least two stops exist (`BKE_colorband_element_remove`).
    /// Returns the new active index.
    pub fn remove_stop(&mut self, index: usize) -> Option<usize> {
        if self.stops.len() < 2 || index >= self.stops.len() {
            return None;
        }
        self.stops.remove(index);
        Some(index.saturating_sub(1).min(self.stops.len() - 1))
    }

    /// Moves stop `index` to `position` (`0.0..=1.0`), re-sorts, and returns its new index.
    pub fn move_stop(&mut self, index: usize, position: f32) -> usize {
        if self.stops.is_empty() {
            return 0;
        }
        let idx = index.min(self.stops.len() - 1);
        self.stops[idx].position = clamp_unit(position, self.stops[idx].position);
        self.sort_tracking(idx)
    }

    /// Flips all stops horizontally (`pos -> 1.0 - pos`) and returns the flipped active index.
    pub fn flip(&mut self, active: usize) -> usize {
        let len = self.stops.len();
        if len == 0 {
            return 0;
        }
        self.stops.reverse();
        for stop in &mut self.stops {
            stop.position = (1.0 - stop.position).clamp(0.0, 1.0);
        }
        len - 1 - active.min(len - 1)
    }

    /// Spaces all stops evenly across `[0.0, 1.0]`.
    pub fn distribute_evenly(&mut self) {
        let tot = self.stops.len();
        if tot <= 1 {
            return;
        }
        let gap = 1.0 / (tot - 1) as f32;
        for (i, stop) in self.stops.iter_mut().enumerate() {
            stop.position = if i + 1 == tot {
                1.0
            } else {
                (i as f32 * gap).clamp(0.0, 1.0)
            };
        }
    }

    /// Spaces all stops starting from `0.0` with gap `1.0 / tot`.
    pub fn distribute_from_left(&mut self) {
        let tot = self.stops.len();
        if tot <= 1 {
            return;
        }
        let gap = 1.0 / tot as f32;
        for (i, stop) in self.stops.iter_mut().enumerate() {
            stop.position = (i as f32 * gap).clamp(0.0, 1.0);
        }
    }

    fn sort_tracking(&mut self, tracked: usize) -> usize {
        let mut tagged: Vec<(usize, ColorRampStop)> = self.stops.iter().copied().enumerate().collect();
        tagged.sort_by(|(_, a), (_, b)| a.position.total_cmp(&b.position));
        let mut new_idx = 0usize;
        for (i, (orig, stop)) in tagged.into_iter().enumerate() {
            self.stops[i] = stop;
            if orig == tracked {
                new_idx = i;
            }
        }
        new_idx
    }
}

/// Port of Blender's `key_curve_position_weights` for `KEY_CARDINAL` and `KEY_BSPLINE`.
fn key_curve_position_weights(t: f32, interp: ColorRampInterpolation) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    match interp {
        ColorRampInterpolation::Cardinal => {
            let fc = 0.71_f32;
            [
                -fc * t3 + 2.0 * fc * t2 - fc * t,
                (2.0 - fc) * t3 + (fc - 3.0) * t2 + 1.0,
                (fc - 2.0) * t3 + (3.0 - 2.0 * fc) * t2 + fc * t,
                fc * t3 - fc * t2,
            ]
        }
        ColorRampInterpolation::BSpline => [
            -(1.0 / 6.0) * t3 + 0.5 * t2 - 0.5 * t + (1.0 / 6.0),
            0.5 * t3 - t2 + (2.0 / 3.0),
            -0.5 * t3 + 0.5 * t2 + 0.5 * t + (1.0 / 6.0),
            (1.0 / 6.0) * t3,
        ],
        _ => [0.0, 1.0 - t, t, 0.0],
    }
}

/// Port of Blender's `colorband_hue_interp`.
fn colorband_hue_interp(
    hue_mode: ColorRampHueInterpolation,
    mfac: f32,
    fac: f32,
    h1: f32,
    h2: f32,
) -> f32 {
    let h1 = h1.rem_euclid(1.0);
    let h2 = h2.rem_euclid(1.0);
    let mode = match hue_mode {
        ColorRampHueInterpolation::Near => {
            if h1 < h2 && (h2 - h1) > 0.5 {
                1
            } else if h1 > h2 && (h2 - h1) < -0.5 {
                2
            } else {
                0
            }
        }
        ColorRampHueInterpolation::Far => {
            if (h1 - h2).abs() < 1e-7 || (h1 < h2 && (h2 - h1) < 0.5) {
                1
            } else if h1 > h2 && (h2 - h1) > -0.5 {
                2
            } else {
                0
            }
        }
        ColorRampHueInterpolation::CounterClockwise => {
            if h1 > h2 {
                2
            } else {
                0
            }
        }
        ColorRampHueInterpolation::Clockwise => {
            if h1 < h2 {
                1
            } else {
                0
            }
        }
    };
    let h_interp = match mode {
        1 => mfac * (h1 + 1.0) + fac * h2,
        2 => mfac * h1 + fac * (h2 + 1.0),
        _ => mfac * h1 + fac * h2,
    };
    h_interp.rem_euclid(1.0)
}

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let c = max - min;
    let h = if c <= 1e-7 {
        0.0
    } else if max == r {
        ((g - b) / c).rem_euclid(6.0) / 6.0
    } else if max == g {
        (((b - r) / c) + 2.0) / 6.0
    } else {
        (((r - g) / c) + 4.0) / 6.0
    };
    let s = if max <= 1e-7 { 0.0 } else { c / max };
    [h.rem_euclid(1.0), s, max]
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let i = h6.floor() as i32;
    let f = h6 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let [r, g, b] = match i.rem_euclid(6) {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    };
    [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let c = max - min;
    let l = 0.5 * (max + min);
    let h = if c <= 1e-7 {
        0.0
    } else if max == r {
        ((g - b) / c).rem_euclid(6.0) / 6.0
    } else if max == g {
        (((b - r) / c) + 2.0) / 6.0
    } else {
        (((r - g) / c) + 4.0) / 6.0
    };
    let s = if c <= 1e-7 {
        0.0
    } else {
        c / (1.0 - (2.0 * l - 1.0).abs()).max(1e-7)
    };
    [h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0)]
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h6 = h.rem_euclid(1.0) * 6.0;
    let x = c * (1.0 - (h6.rem_euclid(2.0) - 1.0).abs());
    let (r1, g1, b1) = match h6.floor() as i32 % 6 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - 0.5 * c;
    [
        (r1 + m).clamp(0.0, 1.0),
        (g1 + m).clamp(0.0, 1.0),
        (b1 + m).clamp(0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_rgba_near(actual: [f32; 4], expected: [f32; 4], tol: f32) {
        for i in 0..4 {
            assert!(
                (actual[i] - expected[i]).abs() <= tol,
                "channel {i}: actual={actual:?} expected={expected:?} (tol={tol})"
            );
        }
    }

    #[test]
    fn default_matches_blender_black_to_white() {
        let ramp = ColorRampParams::default();
        assert_eq!(ramp.color_mode, ColorRampColorMode::Rgb);
        assert_eq!(ramp.interpolation, ColorRampInterpolation::Linear);
        assert_eq!(ramp.hue_interpolation, ColorRampHueInterpolation::Near);
        assert_eq!(ramp.stops.len(), 2);
        assert_rgba_near(ramp.evaluate(-0.5), [0.0, 0.0, 0.0, 1.0], 1e-5);
        assert_rgba_near(ramp.evaluate(0.0), [0.0, 0.0, 0.0, 1.0], 1e-5);
        assert_rgba_near(ramp.evaluate(0.5), [0.5, 0.5, 0.5, 1.0], 1e-5);
        assert_rgba_near(ramp.evaluate(1.0), [1.0, 1.0, 1.0, 1.0], 1e-5);
        assert_rgba_near(ramp.evaluate(1.5), [1.0, 1.0, 1.0, 1.0], 1e-5);
    }

    #[test]
    fn single_stop_constant_everywhere() {
        let ramp = ColorRampParams {
            stops: vec![ColorRampStop::new(0.4, 0.2, 0.6, 0.8, 0.5)],
            ..Default::default()
        };
        assert_rgba_near(ramp.evaluate(0.0), [0.2, 0.6, 0.8, 0.5], 1e-5);
        assert_rgba_near(ramp.evaluate(0.9), [0.2, 0.6, 0.8, 0.5], 1e-5);
    }

    #[test]
    fn ease_constant_cardinal_bspline_modes() {
        let mut ramp = ColorRampParams {
            interpolation: ColorRampInterpolation::Constant,
            stops: vec![
                ColorRampStop::new(0.2, 1.0, 0.0, 0.0, 1.0),
                ColorRampStop::new(0.8, 0.0, 0.0, 1.0, 1.0),
            ],
            ..Default::default()
        };
        assert_rgba_near(ramp.evaluate(0.5), [1.0, 0.0, 0.0, 1.0], 1e-5);
        assert_rgba_near(ramp.evaluate(0.8), [0.0, 0.0, 1.0, 1.0], 1e-5);

        ramp.interpolation = ColorRampInterpolation::Ease;
        // At t = 0.25 between 0.2 and 0.8 -> local fac = (0.35 - 0.8)/(0.2 - 0.8) = 0.75 from right (0.25 from left)
        let eased = ramp.evaluate(0.35);
        let fac = 0.75_f32;
        let ef = 3.0 * fac * fac - 2.0 * fac * fac * fac;
        assert_rgba_near(eased, [ef, 0.0, 1.0 - ef, 1.0], 1e-5);

        ramp.stops = vec![
            ColorRampStop::new(0.0, 0.0, 0.0, 0.0, 1.0),
            ColorRampStop::new(0.33, 1.0, 0.0, 0.0, 1.0),
            ColorRampStop::new(0.66, 0.0, 1.0, 0.0, 1.0),
            ColorRampStop::new(1.0, 0.0, 0.0, 1.0, 1.0),
        ];
        ramp.interpolation = ColorRampInterpolation::Cardinal;
        let c_mid = ramp.evaluate(0.5);
        assert!(c_mid[0] > 0.2 && c_mid[1] > 0.2);

        ramp.interpolation = ColorRampInterpolation::BSpline;
        let b_mid = ramp.evaluate(0.5);
        assert!(b_mid[0] > 0.2 && b_mid[1] > 0.2);
    }

    #[test]
    fn hsv_and_hsl_hue_interpolation_modes() {
        // Red (h=0) to Blue (h=2/3)
        let base_stops = vec![
            ColorRampStop::new(0.0, 1.0, 0.0, 0.0, 1.0),
            ColorRampStop::new(1.0, 0.0, 0.0, 1.0, 1.0),
        ];

        for mode in [ColorRampColorMode::Hsv, ColorRampColorMode::Hsl] {
            let near = ColorRampParams {
                color_mode: mode,
                hue_interpolation: ColorRampHueInterpolation::Near,
                stops: base_stops.clone(),
                ..Default::default()
            };
            // Shortest arc Red (0) -> Magenta (5/6) -> Blue (4/6): high R and B, zero G
            let n = near.evaluate(0.5);
            assert!(n[0] > 0.8 && n[2] > 0.8 && n[1] < 0.05, "{mode:?} near={n:?}");

            let far = ColorRampParams {
                color_mode: mode,
                hue_interpolation: ColorRampHueInterpolation::Far,
                stops: base_stops.clone(),
                ..Default::default()
            };
            // Longest arc Red (0) -> Green (2/6) -> Blue (4/6): green midpoint
            let f = far.evaluate(0.5);
            assert!(f[1] > 0.8 && f[0] < 0.05 && f[2] < 0.05, "{mode:?} far={f:?}");

            let cw = ColorRampParams {
                color_mode: mode,
                hue_interpolation: ColorRampHueInterpolation::Clockwise,
                stops: base_stops.clone(),
                ..Default::default()
            };
            // In Blender, h1 is the right stop (blue=2/3) and h2 is the left stop (red=0):
            // CW travels blue (2/3) -> green (1/3) -> red (0).
            let c = cw.evaluate(0.5);
            assert!(c[1] > 0.8, "{mode:?} cw={c:?}");

            let ccw = ColorRampParams {
                color_mode: mode,
                hue_interpolation: ColorRampHueInterpolation::CounterClockwise,
                stops: base_stops.clone(),
                ..Default::default()
            };
            // CCW travels blue (2/3) -> magenta (5/6) -> red (1.0).
            let cc = ccw.evaluate(0.5);
            assert!(cc[0] > 0.8 && cc[2] > 0.8, "{mode:?} ccw={cc:?}");
        }
    }

    #[test]
    fn stop_editing_helpers_and_sanitize() {
        let mut ramp = ColorRampParams::default();
        let added = ramp.add_stop_after(0).unwrap();
        assert_eq!(added, 1);
        assert_eq!(ramp.stops.len(), 3);
        assert!((ramp.stops[1].position - 0.5).abs() < 1e-5);

        let moved = ramp.move_stop(1, 0.9);
        assert_eq!(moved, 1);
        let flipped = ramp.flip(1);
        assert_eq!(flipped, 1);
        assert!((ramp.stops[0].position - 0.0).abs() < 1e-5);
        assert!((ramp.stops[1].position - 0.1).abs() < 1e-5);
        assert!((ramp.stops[2].position - 1.0).abs() < 1e-5);

        ramp.distribute_evenly();
        assert!((ramp.stops[1].position - 0.5).abs() < 1e-5);

        ramp.distribute_from_left();
        assert!((ramp.stops[0].position - 0.0).abs() < 1e-5);
        assert!((ramp.stops[1].position - (1.0 / 3.0)).abs() < 1e-5);
        assert!((ramp.stops[2].position - (2.0 / 3.0)).abs() < 1e-5);

        let next_active = ramp.remove_stop(1).unwrap();
        assert_eq!(next_active, 0);
        assert_eq!(ramp.stops.len(), 2);
        assert!(ramp.remove_stop(0).is_some());
        assert!(ramp.remove_stop(0).is_none());

        let mut empty = ColorRampParams {
            factor: f32::NAN,
            stops: Vec::new(),
            ..Default::default()
        };
        empty.sanitize();
        assert_eq!(empty.factor, DEFAULT_COLOR_RAMP_FACTOR);
        assert_eq!(empty.stops.len(), 2);
    }
}
