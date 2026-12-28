//! Platform-agnostic linear gradient and fill model used by color pickers and surfaces.

use serde::{Deserialize, Serialize};

use crate::color::Color;

pub const MIN_GRADIENT_STOPS: usize = 2;
pub const MAX_GRADIENT_STOPS: usize = 8;

/// One color + opacity stop along a [`LinearGradient`] (`0.0..=1.0`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub position: f32,
    pub color: Color,
}

impl GradientStop {
    pub fn new(position: f32, color: Color) -> Self {
        let pos = if position.is_finite() {
            position.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            position: pos,
            color,
        }
    }

    pub fn with_position(mut self, position: f32) -> Self {
        self.position = if position.is_finite() {
            position.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self
    }

    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }
}

/// Multi-stop linear gradient (`MIN_GRADIENT_STOPS..=MAX_GRADIENT_STOPS`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinearGradient {
    /// Angle in degrees `[0, 360)`, where `0` points up and `90` points right (CSS convention).
    pub angle: f32,
    pub stops: Vec<GradientStop>,
}

impl LinearGradient {
    fn normalize_angle(angle: f32) -> f32 {
        if !angle.is_finite() {
            return 0.0;
        }
        let wrapped = angle.rem_euclid(360.0);
        if wrapped >= 360.0 || wrapped.abs() < 1e-6 {
            0.0
        } else {
            wrapped
        }
    }

    pub fn new(angle: f32, stops: Vec<GradientStop>) -> Self {
        let angle = Self::normalize_angle(angle);
        let mut normalized: Vec<GradientStop> = stops
            .into_iter()
            .take(MAX_GRADIENT_STOPS)
            .map(|s| GradientStop::new(s.position, s.color))
            .collect();

        normalized.sort_by(|a, b| a.position.total_cmp(&b.position));

        match normalized.len() {
            0 => {
                normalized.push(GradientStop::new(0.0, Color::WHITE));
                normalized.push(GradientStop::new(1.0, Color::BLACK));
            }
            1 => {
                let c = normalized[0].color;
                normalized = vec![GradientStop::new(0.0, c), GradientStop::new(1.0, c)];
            }
            _ => {}
        }

        Self {
            angle,
            stops: normalized,
        }
    }

    pub fn two_stop(angle: f32, start: Color, end: Color) -> Self {
        Self::new(
            angle,
            vec![GradientStop::new(0.0, start), GradientStop::new(1.0, end)],
        )
    }

    /// Creates a gradient fading `color` from full opacity (`1.0`) to transparent (`0.0`).
    pub fn opacity_fade(angle: f32, color: Color) -> Self {
        Self::two_stop(angle, color.with_alpha(1.0), color.with_alpha(0.0))
    }

    /// Evaluates the interpolated color (RGB + alpha) at normalized offset `t` (`0.0..=1.0`).
    pub fn sample(&self, t: f32) -> Color {
        if self.stops.is_empty() {
            return Color::TRANSPARENT;
        }
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.stops.len() == 1 || t <= self.stops[0].position {
            return self.stops[0].color;
        }
        let last = self.stops.len() - 1;
        if t >= self.stops[last].position {
            return self.stops[last].color;
        }
        for pair in self.stops.windows(2) {
            let (s0, s1) = (pair[0], pair[1]);
            if t <= s1.position {
                let span = s1.position - s0.position;
                if span < 1e-6 {
                    return s1.color;
                }
                let local = ((t - s0.position) / span).clamp(0.0, 1.0);
                return s0.color.mix(s1.color, local);
            }
        }
        self.stops[last].color
    }

    pub fn with_angle(&self, angle: f32) -> Self {
        Self::new(angle, self.stops.clone())
    }

    pub fn reversed(&self) -> Self {
        let stops = self
            .stops
            .iter()
            .map(|s| GradientStop::new((1.0 - s.position).clamp(0.0, 1.0), s.color))
            .collect();
        Self::new(self.angle, stops)
    }

    pub fn set_stop_color(&self, index: usize, color: Color) -> Self {
        let mut next = self.stops.clone();
        if let Some(stop) = next.get_mut(index) {
            stop.color = color;
        }
        Self::new(self.angle, next)
    }

    /// Moves stop `index` to `position` and returns `(updated_gradient, new_index_of_moved_stop)`.
    pub fn move_stop(&self, index: usize, position: f32) -> (Self, usize) {
        if self.stops.is_empty() {
            return (Self::new(self.angle, Vec::new()), 0);
        }
        let clamped_idx = index.min(self.stops.len() - 1);
        let pos = if position.is_finite() {
            position.clamp(0.0, 1.0)
        } else {
            0.0
        };

        let mut indexed: Vec<(usize, GradientStop)> = self
            .stops
            .iter()
            .copied()
            .enumerate()
            .map(|(i, mut s)| {
                if i == clamped_idx {
                    s.position = pos;
                }
                (i, s)
            })
            .collect();

        indexed.sort_by(|a, b| a.1.position.total_cmp(&b.1.position));
        let new_idx = indexed
            .iter()
            .position(|(orig_i, _)| *orig_i == clamped_idx)
            .unwrap_or(0);
        let stops = indexed.into_iter().map(|(_, s)| s).collect();
        (Self::new(self.angle, stops), new_idx)
    }

    /// Inserts a sampled stop at `position` and returns `(updated_gradient, inserted_or_nearest_index)`.
    pub fn add_stop_at(&self, position: f32) -> (Self, usize) {
        let pos = if position.is_finite() {
            position.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.stops.len() >= MAX_GRADIENT_STOPS {
            let nearest = self
                .stops
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    (a.position - pos)
                        .abs()
                        .total_cmp(&(b.position - pos).abs())
                })
                .map(|(i, _)| i)
                .unwrap_or(0);
            return (self.clone(), nearest);
        }

        let sampled = self.sample(pos);
        let mut tagged: Vec<(bool, GradientStop)> =
            self.stops.iter().copied().map(|s| (false, s)).collect();
        tagged.push((true, GradientStop::new(pos, sampled)));
        tagged.sort_by(|a, b| a.1.position.total_cmp(&b.1.position));
        let new_idx = tagged.iter().position(|(is_new, _)| *is_new).unwrap_or(0);
        let stops = tagged.into_iter().map(|(_, s)| s).collect();
        (Self::new(self.angle, stops), new_idx)
    }

    /// Inserts a new stop at the midpoint next to `selected` (or across the widest gap if coincident).
    pub fn add_stop_midpoint(&self, selected: usize) -> (Self, usize) {
        if self.stops.len() < MIN_GRADIENT_STOPS {
            return self.add_stop_at(0.5);
        }
        let sel = selected.min(self.stops.len() - 1);
        let neighbor_mid = if sel + 1 < self.stops.len() {
            let gap = (self.stops[sel + 1].position - self.stops[sel].position).abs();
            (gap >= 1e-4).then(|| 0.5 * (self.stops[sel].position + self.stops[sel + 1].position))
        } else {
            let gap = (self.stops[sel].position - self.stops[sel - 1].position).abs();
            (gap >= 1e-4).then(|| 0.5 * (self.stops[sel - 1].position + self.stops[sel].position))
        };

        let target = neighbor_mid.unwrap_or_else(|| {
            self.stops
                .windows(2)
                .max_by(|a, b| {
                    (a[1].position - a[0].position)
                        .abs()
                        .total_cmp(&(b[1].position - b[0].position).abs())
                })
                .map(|w| 0.5 * (w[0].position + w[1].position))
                .unwrap_or(0.5)
        });

        self.add_stop_at(target)
    }

    /// Removes stop `index` while keeping at least `MIN_GRADIENT_STOPS`.
    pub fn remove_stop(&self, index: usize) -> (Self, usize) {
        if self.stops.len() <= MIN_GRADIENT_STOPS || index >= self.stops.len() {
            return (self.clone(), index.min(self.stops.len().saturating_sub(1)));
        }
        let mut next = self.stops.clone();
        next.remove(index);
        let updated = Self::new(self.angle, next);
        let next_sel = index.min(updated.stops.len().saturating_sub(1));
        (updated, next_sel)
    }

    pub fn to_css(&self) -> String {
        let angle_str = if (self.angle - self.angle.round()).abs() < 0.05 {
            format!("{:.0}", self.angle.round())
        } else {
            format!("{:.1}", self.angle)
        };
        let stops: Vec<String> = self
            .stops
            .iter()
            .map(|s| {
                let pct = (s.position * 100.0).round();
                format!("{} {pct:.0}%", s.color.to_hex())
            })
            .collect();
        format!("linear-gradient({angle_str}deg, {})", stops.join(", "))
    }

    pub fn summary_label(&self) -> String {
        format!("{:.0}° · {} stops", self.angle, self.stops.len())
    }
}

/// How a gradient repeats outside its `[0.0..=1.0]` stop range (matches SVG `spreadMethod`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientSpread {
    #[default]
    Pad,
    Reflect,
    Repeat,
}

impl GradientSpread {
    pub fn is_default(&self) -> bool {
        *self == Self::Pad
    }
}

fn normalize_stops(stops: Vec<GradientStop>) -> Vec<GradientStop> {
    let mut normalized: Vec<GradientStop> = stops
        .into_iter()
        .take(MAX_GRADIENT_STOPS)
        .map(|s| GradientStop::new(s.position, s.color))
        .collect();
    normalized.sort_by(|a, b| a.position.total_cmp(&b.position));
    match normalized.len() {
        0 => {
            normalized.push(GradientStop::new(0.0, Color::WHITE));
            normalized.push(GradientStop::new(1.0, Color::BLACK));
        }
        1 => {
            let c = normalized[0].color;
            normalized = vec![GradientStop::new(0.0, c), GradientStop::new(1.0, c)];
        }
        _ => {}
    }
    normalized
}

fn sample_stops(stops: &[GradientStop], t: f32) -> Color {
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if stops.len() == 1 || t <= stops[0].position {
        return stops[0].color;
    }
    let last = stops.len() - 1;
    if t >= stops[last].position {
        return stops[last].color;
    }
    for pair in stops.windows(2) {
        let (s0, s1) = (pair[0], pair[1]);
        if t <= s1.position {
            let span = s1.position - s0.position;
            if span < 1e-6 {
                return s1.color;
            }
            let local = ((t - s0.position) / span).clamp(0.0, 1.0);
            return s0.color.mix(s1.color, local);
        }
    }
    stops[last].color
}

fn apply_spread(t: f32, spread: GradientSpread) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    match spread {
        GradientSpread::Pad => t.clamp(0.0, 1.0),
        GradientSpread::Repeat => t.rem_euclid(1.0),
        GradientSpread::Reflect => {
            let m = t.rem_euclid(2.0);
            if m <= 1.0 { m } else { 2.0 - m }
        }
    }
}

/// Multi-stop radial gradient (`MIN_GRADIENT_STOPS..=MAX_GRADIENT_STOPS`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RadialGradient {
    /// Normalized center `[cx, cy]` in `0.0..=1.0` (defaults `[0.5, 0.5]`).
    pub center: [f32; 2],
    /// Normalized radius (`0.05..=2.0`, defaults `0.5`).
    pub radius: f32,
    #[serde(default, skip_serializing_if = "GradientSpread::is_default")]
    pub spread: GradientSpread,
    pub stops: Vec<GradientStop>,
}

impl RadialGradient {
    fn clamp_center(center: [f32; 2]) -> [f32; 2] {
        [
            if center[0].is_finite() {
                center[0].clamp(0.0, 1.0)
            } else {
                0.5
            },
            if center[1].is_finite() {
                center[1].clamp(0.0, 1.0)
            } else {
                0.5
            },
        ]
    }

    fn clamp_radius(radius: f32) -> f32 {
        if radius.is_finite() {
            radius.clamp(0.05, 2.0)
        } else {
            0.5
        }
    }

    pub fn new(center: [f32; 2], radius: f32, stops: Vec<GradientStop>) -> Self {
        Self {
            center: Self::clamp_center(center),
            radius: Self::clamp_radius(radius),
            spread: GradientSpread::Pad,
            stops: normalize_stops(stops),
        }
    }

    pub fn centered(stops: Vec<GradientStop>) -> Self {
        Self::new([0.5, 0.5], 0.5, stops)
    }

    pub fn two_stop(start: Color, end: Color) -> Self {
        Self::centered(vec![
            GradientStop::new(0.0, start),
            GradientStop::new(1.0, end),
        ])
    }

    pub fn from_linear(linear: &LinearGradient) -> Self {
        Self::centered(linear.stops.clone())
    }

    pub fn to_linear(&self, angle: f32) -> LinearGradient {
        LinearGradient::new(angle, self.stops.clone())
    }

    pub fn sample(&self, t: f32) -> Color {
        sample_stops(&self.stops, apply_spread(t, self.spread))
    }

    pub fn with_center(&self, cx: f32, cy: f32) -> Self {
        Self {
            center: Self::clamp_center([cx, cy]),
            radius: self.radius,
            spread: self.spread,
            stops: self.stops.clone(),
        }
    }

    pub fn with_radius(&self, radius: f32) -> Self {
        Self {
            center: self.center,
            radius: Self::clamp_radius(radius),
            spread: self.spread,
            stops: self.stops.clone(),
        }
    }

    pub fn with_spread(&self, spread: GradientSpread) -> Self {
        Self {
            center: self.center,
            radius: self.radius,
            spread,
            stops: self.stops.clone(),
        }
    }

    pub fn reversed(&self) -> Self {
        let stops = self
            .stops
            .iter()
            .map(|s| GradientStop::new((1.0 - s.position).clamp(0.0, 1.0), s.color))
            .collect();
        Self {
            center: self.center,
            radius: self.radius,
            spread: self.spread,
            stops: normalize_stops(stops),
        }
    }

    pub fn set_stop_color(&self, index: usize, color: Color) -> Self {
        let mut next = self.stops.clone();
        if let Some(stop) = next.get_mut(index) {
            stop.color = color;
        }
        Self {
            center: self.center,
            radius: self.radius,
            spread: self.spread,
            stops: normalize_stops(next),
        }
    }

    pub fn move_stop(&self, index: usize, position: f32) -> (Self, usize) {
        if self.stops.is_empty() {
            return (Self::centered(Vec::new()), 0);
        }
        let clamped_idx = index.min(self.stops.len() - 1);
        let pos = if position.is_finite() {
            position.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut indexed: Vec<(usize, GradientStop)> = self
            .stops
            .iter()
            .copied()
            .enumerate()
            .map(|(i, mut s)| {
                if i == clamped_idx {
                    s.position = pos;
                }
                (i, s)
            })
            .collect();
        indexed.sort_by(|a, b| a.1.position.total_cmp(&b.1.position));
        let new_idx = indexed
            .iter()
            .position(|(orig_i, _)| *orig_i == clamped_idx)
            .unwrap_or(0);
        let stops = normalize_stops(indexed.into_iter().map(|(_, s)| s).collect());
        (
            Self {
                center: self.center,
                radius: self.radius,
                spread: self.spread,
                stops,
            },
            new_idx,
        )
    }

    pub fn add_stop_at(&self, position: f32) -> (Self, usize) {
        let pos = if position.is_finite() {
            position.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.stops.len() >= MAX_GRADIENT_STOPS {
            let nearest = self
                .stops
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    (a.position - pos)
                        .abs()
                        .total_cmp(&(b.position - pos).abs())
                })
                .map(|(i, _)| i)
                .unwrap_or(0);
            return (self.clone(), nearest);
        }
        let sampled = sample_stops(&self.stops, pos);
        let mut tagged: Vec<(bool, GradientStop)> =
            self.stops.iter().copied().map(|s| (false, s)).collect();
        tagged.push((true, GradientStop::new(pos, sampled)));
        tagged.sort_by(|a, b| a.1.position.total_cmp(&b.1.position));
        let new_idx = tagged.iter().position(|(is_new, _)| *is_new).unwrap_or(0);
        let stops = normalize_stops(tagged.into_iter().map(|(_, s)| s).collect());
        (
            Self {
                center: self.center,
                radius: self.radius,
                spread: self.spread,
                stops,
            },
            new_idx,
        )
    }

    pub fn add_stop_midpoint(&self, selected: usize) -> (Self, usize) {
        if self.stops.len() < MIN_GRADIENT_STOPS {
            return self.add_stop_at(0.5);
        }
        let sel = selected.min(self.stops.len() - 1);
        let neighbor_mid = if sel + 1 < self.stops.len() {
            let gap = (self.stops[sel + 1].position - self.stops[sel].position).abs();
            (gap >= 1e-4).then(|| 0.5 * (self.stops[sel].position + self.stops[sel + 1].position))
        } else {
            let gap = (self.stops[sel].position - self.stops[sel - 1].position).abs();
            (gap >= 1e-4).then(|| 0.5 * (self.stops[sel - 1].position + self.stops[sel].position))
        };
        let target = neighbor_mid.unwrap_or_else(|| {
            self.stops
                .windows(2)
                .max_by(|a, b| {
                    (a[1].position - a[0].position)
                        .abs()
                        .total_cmp(&(b[1].position - b[0].position).abs())
                })
                .map(|w| 0.5 * (w[0].position + w[1].position))
                .unwrap_or(0.5)
        });
        self.add_stop_at(target)
    }

    pub fn remove_stop(&self, index: usize) -> (Self, usize) {
        if self.stops.len() <= MIN_GRADIENT_STOPS || index >= self.stops.len() {
            return (self.clone(), index.min(self.stops.len().saturating_sub(1)));
        }
        let mut next = self.stops.clone();
        next.remove(index);
        let updated = Self {
            center: self.center,
            radius: self.radius,
            spread: self.spread,
            stops: normalize_stops(next),
        };
        let next_sel = index.min(updated.stops.len().saturating_sub(1));
        (updated, next_sel)
    }

    pub fn to_css(&self) -> String {
        let stops: Vec<String> = self
            .stops
            .iter()
            .map(|s| {
                let pct = (s.position * 100.0).round();
                format!("{} {pct:.0}%", s.color.to_hex())
            })
            .collect();
        format!(
            "radial-gradient(circle at {:.0}% {:.0}%, {})",
            self.center[0] * 100.0,
            self.center[1] * 100.0,
            stops.join(", ")
        )
    }

    pub fn summary_label(&self) -> String {
        format!(
            "Radial · {:.0}% · {} stops",
            self.radius * 100.0,
            self.stops.len()
        )
    }
}

/// Minimum number of control points in a [`FreeformGradient`].
pub const MIN_FREEFORM_POINTS: usize = 2;
/// Maximum number of control points in a [`FreeformGradient`].
pub const MAX_FREEFORM_POINTS: usize = 16;

fn sample_stops_raw(stops: &[GradientStop], t: f32) -> Color {
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    if stops.len() == 1 {
        return stops[0].color;
    }
    if t <= stops[0].position {
        return stops[0].color;
    }
    for w in stops.windows(2) {
        let a = w[0];
        let b = w[1];
        if t <= b.position {
            let span = (b.position - a.position).max(1e-6);
            let k = ((t - a.position) / span).clamp(0.0, 1.0);
            return Color {
                r: a.color.r + (b.color.r - a.color.r) * k,
                g: a.color.g + (b.color.g - a.color.g) * k,
                b: a.color.b + (b.color.b - a.color.b) * k,
                a: a.color.a + (b.color.a - a.color.a) * k,
            };
        }
    }
    stops[stops.len() - 1].color
}

fn add_stop_at_vec(stops: &[GradientStop], pos: f32) -> (Vec<GradientStop>, usize) {
    let clamped = pos.clamp(0.0, 1.0);
    if stops.len() >= MAX_GRADIENT_STOPS {
        let best = stops
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (a.position - clamped).abs().total_cmp(&(b.position - clamped).abs()))
            .map(|(i, _)| i)
            .unwrap_or(0);
        return (stops.to_vec(), best);
    }
    let color = sample_stops_raw(stops, clamped);
    let mut tagged: Vec<(bool, usize, GradientStop)> = stops
        .iter()
        .copied()
        .enumerate()
        .map(|(i, s)| (false, i, s))
        .collect();
    let tag_id = tagged.len();
    tagged.push((true, tag_id, GradientStop::new(clamped, color)));
    tagged.sort_by(|a, b| a.2.position.total_cmp(&b.2.position).then_with(|| a.1.cmp(&b.1)));
    let idx = tagged.iter().position(|(is_new, _, _)| *is_new).unwrap_or(0);
    (tagged.into_iter().map(|(_, _, s)| s).collect(), idx)
}

fn add_stop_midpoint_vec(stops: &[GradientStop], after_index: usize) -> (Vec<GradientStop>, usize) {
    let target = stops
        .get(after_index)
        .zip(stops.get(after_index + 1))
        .map(|(a, b)| 0.5 * (a.position + b.position))
        .unwrap_or_else(|| {
            stops
                .windows(2)
                .max_by(|a, b| {
                    (a[1].position - a[0].position)
                        .abs()
                        .total_cmp(&(b[1].position - b[0].position).abs())
                })
                .map(|w| 0.5 * (w[0].position + w[1].position))
                .unwrap_or(0.5)
        });
    add_stop_at_vec(stops, target)
}

fn remove_stop_vec(stops: &[GradientStop], index: usize) -> (Vec<GradientStop>, usize) {
    if stops.len() <= MIN_GRADIENT_STOPS || index >= stops.len() {
        return (stops.to_vec(), index.min(stops.len().saturating_sub(1)));
    }
    let mut next = stops.to_vec();
    next.remove(index);
    let next_sel = index.min(next.len().saturating_sub(1));
    (normalize_stops(next), next_sel)
}

/// Multi-stop conic (angle sweep) gradient.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConicGradient {
    pub center: [f32; 2],
    /// Starting angle in degrees (`0°` points along `+X`, clockwise in Y-down space).
    pub angle: f32,
    #[serde(default)]
    pub spread: GradientSpread,
    pub stops: Vec<GradientStop>,
}

impl ConicGradient {
    pub fn new(center: [f32; 2], angle: f32, stops: Vec<GradientStop>) -> Self {
        let cx = if center[0].is_finite() { center[0] } else { 0.5 };
        let cy = if center[1].is_finite() { center[1] } else { 0.5 };
        let angle = if angle.is_finite() {
            angle.rem_euclid(360.0)
        } else {
            0.0
        };
        Self {
            center: [cx, cy],
            angle,
            spread: GradientSpread::Pad,
            stops: normalize_stops(stops),
        }
    }

    pub fn from_linear(g: &LinearGradient) -> Self {
        Self::new([0.5, 0.5], 0.0, g.stops.clone())
    }

    pub fn to_linear(&self, angle: f32) -> LinearGradient {
        LinearGradient::new(angle, self.stops.clone())
    }

    pub fn sample(&self, t: f32) -> Color {
        sample_stops_raw(&self.stops, apply_spread(t, self.spread))
    }

    pub fn eval_at(&self, u: f32, v: f32) -> Color {
        let dx = u - self.center[0];
        let dy = v - self.center[1];
        let theta = dy.atan2(dx) - self.angle.to_radians();
        let t = theta.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        self.sample(t)
    }

    pub fn with_center(&self, center: [f32; 2]) -> Self {
        let mut next = self.clone();
        next.center = [
            if center[0].is_finite() { center[0] } else { 0.5 },
            if center[1].is_finite() { center[1] } else { 0.5 },
        ];
        next
    }

    pub fn with_angle(&self, angle: f32) -> Self {
        let mut next = self.clone();
        next.angle = if angle.is_finite() {
            angle.rem_euclid(360.0)
        } else {
            0.0
        };
        next
    }

    pub fn with_spread(&self, spread: GradientSpread) -> Self {
        let mut next = self.clone();
        next.spread = spread;
        next
    }

    pub fn with_stop_color(&self, index: usize, color: Color) -> Self {
        let mut next = self.clone();
        if let Some(stop) = next.stops.get_mut(index) {
            stop.color = color;
        }
        next
    }

    pub fn with_stop_position(&self, index: usize, position: f32) -> (Self, usize) {
        let mut tagged: Vec<(usize, GradientStop)> = self
            .stops
            .iter()
            .copied()
            .enumerate()
            .map(|(i, mut s)| {
                if i == index {
                    s.position = position.clamp(0.0, 1.0);
                }
                (i, s)
            })
            .collect();
        tagged.sort_by(|a, b| a.1.position.total_cmp(&b.1.position).then_with(|| a.0.cmp(&b.0)));
        let new_idx = tagged.iter().position(|(orig, _)| *orig == index).unwrap_or(0);
        let mut next = self.clone();
        next.stops = tagged.into_iter().map(|(_, s)| s).collect();
        (next, new_idx)
    }

    pub fn reversed(&self) -> Self {
        let mut next = self.clone();
        next.stops = normalize_stops(
            self.stops
                .iter()
                .map(|s| GradientStop::new(1.0 - s.position, s.color))
                .collect(),
        );
        next
    }

    pub fn add_stop_at(&self, pos: f32) -> (Self, usize) {
        let (stops, idx) = add_stop_at_vec(&self.stops, pos);
        let mut next = self.clone();
        next.stops = stops;
        (next, idx)
    }

    pub fn add_stop_midpoint(&self, after_index: usize) -> (Self, usize) {
        let (stops, idx) = add_stop_midpoint_vec(&self.stops, after_index);
        let mut next = self.clone();
        next.stops = stops;
        (next, idx)
    }

    pub fn remove_stop(&self, index: usize) -> (Self, usize) {
        let (stops, idx) = remove_stop_vec(&self.stops, index);
        let mut next = self.clone();
        next.stops = stops;
        (next, idx)
    }

    pub fn to_css(&self) -> String {
        let stops: Vec<String> = self
            .stops
            .iter()
            .map(|s| format!("{} {:.0}%", s.color.to_hex(), (s.position * 100.0).round()))
            .collect();
        format!(
            "conic-gradient(from {:.0}deg at {:.0}% {:.0}%, {})",
            self.angle,
            self.center[0] * 100.0,
            self.center[1] * 100.0,
            stops.join(", ")
        )
    }

    pub fn summary_label(&self) -> String {
        format!("Conic · {:.0}° · {} stops", self.angle, self.stops.len())
    }
}

/// Multi-stop diamond (rotated L₁ distance) gradient.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiamondGradient {
    pub center: [f32; 2],
    pub radius: f32,
    pub angle: f32,
    #[serde(default)]
    pub spread: GradientSpread,
    pub stops: Vec<GradientStop>,
}

impl DiamondGradient {
    pub fn new(center: [f32; 2], radius: f32, angle: f32, stops: Vec<GradientStop>) -> Self {
        let cx = if center[0].is_finite() { center[0] } else { 0.5 };
        let cy = if center[1].is_finite() { center[1] } else { 0.5 };
        let radius = if radius.is_finite() {
            radius.max(1e-4)
        } else {
            0.5
        };
        let angle = if angle.is_finite() {
            angle.rem_euclid(360.0)
        } else {
            0.0
        };
        Self {
            center: [cx, cy],
            radius,
            angle,
            spread: GradientSpread::Pad,
            stops: normalize_stops(stops),
        }
    }

    pub fn from_linear(g: &LinearGradient) -> Self {
        Self::new([0.5, 0.5], 0.5, 0.0, g.stops.clone())
    }

    pub fn to_linear(&self, angle: f32) -> LinearGradient {
        LinearGradient::new(angle, self.stops.clone())
    }

    pub fn sample(&self, t: f32) -> Color {
        sample_stops_raw(&self.stops, apply_spread(t, self.spread))
    }

    pub fn eval_at(&self, u: f32, v: f32) -> Color {
        let dx = u - self.center[0];
        let dy = v - self.center[1];
        let rad = -self.angle.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let rx = dx * cos_a - dy * sin_a;
        let ry = dx * sin_a + dy * cos_a;
        let t = (rx.abs() + ry.abs()) / self.radius.max(1e-4);
        self.sample(t)
    }

    pub fn with_center(&self, center: [f32; 2]) -> Self {
        let mut next = self.clone();
        next.center = [
            if center[0].is_finite() { center[0] } else { 0.5 },
            if center[1].is_finite() { center[1] } else { 0.5 },
        ];
        next
    }

    pub fn with_radius(&self, radius: f32) -> Self {
        let mut next = self.clone();
        next.radius = if radius.is_finite() {
            radius.max(1e-4)
        } else {
            0.5
        };
        next
    }

    pub fn with_angle(&self, angle: f32) -> Self {
        let mut next = self.clone();
        next.angle = if angle.is_finite() {
            angle.rem_euclid(360.0)
        } else {
            0.0
        };
        next
    }

    pub fn with_spread(&self, spread: GradientSpread) -> Self {
        let mut next = self.clone();
        next.spread = spread;
        next
    }

    pub fn with_stop_color(&self, index: usize, color: Color) -> Self {
        let mut next = self.clone();
        if let Some(stop) = next.stops.get_mut(index) {
            stop.color = color;
        }
        next
    }

    pub fn with_stop_position(&self, index: usize, position: f32) -> (Self, usize) {
        let mut tagged: Vec<(usize, GradientStop)> = self
            .stops
            .iter()
            .copied()
            .enumerate()
            .map(|(i, mut s)| {
                if i == index {
                    s.position = position.clamp(0.0, 1.0);
                }
                (i, s)
            })
            .collect();
        tagged.sort_by(|a, b| a.1.position.total_cmp(&b.1.position).then_with(|| a.0.cmp(&b.0)));
        let new_idx = tagged.iter().position(|(orig, _)| *orig == index).unwrap_or(0);
        let mut next = self.clone();
        next.stops = tagged.into_iter().map(|(_, s)| s).collect();
        (next, new_idx)
    }

    pub fn reversed(&self) -> Self {
        let mut next = self.clone();
        next.stops = normalize_stops(
            self.stops
                .iter()
                .map(|s| GradientStop::new(1.0 - s.position, s.color))
                .collect(),
        );
        next
    }

    pub fn add_stop_at(&self, pos: f32) -> (Self, usize) {
        let (stops, idx) = add_stop_at_vec(&self.stops, pos);
        let mut next = self.clone();
        next.stops = stops;
        (next, idx)
    }

    pub fn add_stop_midpoint(&self, after_index: usize) -> (Self, usize) {
        let (stops, idx) = add_stop_midpoint_vec(&self.stops, after_index);
        let mut next = self.clone();
        next.stops = stops;
        (next, idx)
    }

    pub fn remove_stop(&self, index: usize) -> (Self, usize) {
        let (stops, idx) = remove_stop_vec(&self.stops, index);
        let mut next = self.clone();
        next.stops = stops;
        (next, idx)
    }

    pub fn to_css(&self) -> String {
        let stops: Vec<String> = self
            .stops
            .iter()
            .map(|s| format!("{} {:.0}%", s.color.to_hex(), (s.position * 100.0).round()))
            .collect();
        format!(
            "/* diamond({:.0}deg, {:.0}%) */ radial-gradient(closest-side at {:.0}% {:.0}%, {})",
            self.angle,
            self.radius * 100.0,
            self.center[0] * 100.0,
            self.center[1] * 100.0,
            stops.join(", ")
        )
    }

    pub fn summary_label(&self) -> String {
        format!(
            "Diamond · {:.0}% · {} stops",
            self.radius * 100.0,
            self.stops.len()
        )
    }
}

/// One control point inside a [`FreeformGradient`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FreeformPoint {
    pub pos: [f32; 2],
    pub color: Color,
    pub spread: f32,
}

impl FreeformPoint {
    pub fn new(pos: [f32; 2], color: Color) -> Self {
        Self {
            pos,
            color,
            spread: 1.0,
        }
        .sanitized()
    }

    pub fn with_spread(mut self, spread: f32) -> Self {
        self.spread = if spread.is_finite() {
            spread.clamp(0.1, 4.0)
        } else {
            1.0
        };
        self
    }

    pub fn sanitized(self) -> Self {
        Self {
            pos: [
                if self.pos[0].is_finite() {
                    self.pos[0]
                } else {
                    0.5
                },
                if self.pos[1].is_finite() {
                    self.pos[1]
                } else {
                    0.5
                },
            ],
            color: Color {
                r: self.color.r.clamp(0.0, 1.0),
                g: self.color.g.clamp(0.0, 1.0),
                b: self.color.b.clamp(0.0, 1.0),
                a: self.color.a.clamp(0.0, 1.0),
            },
            spread: if self.spread.is_finite() {
                self.spread.clamp(0.1, 4.0)
            } else {
                1.0
            },
        }
    }
}

pub const DEFAULT_FREEFORM_FALLOFF: f32 = 2.0;
pub const MIN_FREEFORM_FALLOFF: f32 = 0.5;
pub const MAX_FREEFORM_FALLOFF: f32 = 6.0;

fn default_freeform_falloff() -> f32 {
    DEFAULT_FREEFORM_FALLOFF
}

fn is_default_freeform_falloff(v: &f32) -> bool {
    (*v - DEFAULT_FREEFORM_FALLOFF).abs() <= 1e-6
}

/// Scatter-point freeform gradient blended with smooth inverse-distance weighting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FreeformGradient {
    pub points: Vec<FreeformPoint>,
    /// IDW falloff exponent (`0.5..=6.0`, default `2.0`). Lower values blend more broadly.
    #[serde(
        default = "default_freeform_falloff",
        skip_serializing_if = "is_default_freeform_falloff"
    )]
    pub falloff: f32,
}

impl FreeformGradient {
    pub fn new(points: Vec<FreeformPoint>) -> Self {
        let mut pts: Vec<FreeformPoint> = points
            .into_iter()
            .map(FreeformPoint::sanitized)
            .take(MAX_FREEFORM_POINTS)
            .collect();
        if pts.is_empty() {
            pts.push(FreeformPoint::new([0.25, 0.25], Color::WHITE));
        }
        if pts.len() < MIN_FREEFORM_POINTS {
            let first = pts[0];
            pts.push(FreeformPoint::new([0.75, 0.75], first.color));
        }
        Self {
            points: pts,
            falloff: DEFAULT_FREEFORM_FALLOFF,
        }
    }

    pub fn with_falloff(&self, falloff: f32) -> Self {
        let mut next = self.clone();
        next.falloff = if falloff.is_finite() {
            falloff.clamp(MIN_FREEFORM_FALLOFF, MAX_FREEFORM_FALLOFF)
        } else {
            DEFAULT_FREEFORM_FALLOFF
        };
        next
    }

    pub fn default_four_corner() -> Self {
        Self::new(vec![
            FreeformPoint::new([0.2, 0.2], Color::WHITE),
            FreeformPoint::new([0.8, 0.2], Color { r: 0.55, g: 0.55, b: 0.55, a: 1.0 }),
            FreeformPoint::new([0.2, 0.8], Color { r: 0.08, g: 0.08, b: 0.08, a: 1.0 }),
            FreeformPoint::new([0.8, 0.8], Color { r: 0.25, g: 0.25, b: 0.25, a: 1.0 }),
        ])
    }

    pub fn from_linear(g: &LinearGradient) -> Self {
        let count = g.stops.len().clamp(MIN_FREEFORM_POINTS, 4);
        let pts = (0..count)
            .map(|i| {
                let t = i as f32 / (count - 1).max(1) as f32;
                let color = g.sample(t);
                let pos = match (count, i) {
                    (2, 0) => [0.2, 0.5],
                    (2, _) => [0.8, 0.5],
                    (3, 0) => [0.2, 0.25],
                    (3, 1) => [0.5, 0.5],
                    (3, _) => [0.8, 0.75],
                    (_, 0) => [0.2, 0.2],
                    (_, 1) => [0.8, 0.2],
                    (_, 2) => [0.2, 0.8],
                    _ => [0.8, 0.8],
                };
                FreeformPoint::new(pos, color)
            })
            .collect();
        Self::new(pts)
    }

    pub fn to_linear(&self, angle: f32) -> LinearGradient {
        let count = self.points.len().min(MAX_GRADIENT_STOPS).max(MIN_GRADIENT_STOPS);
        let stops = (0..count)
            .map(|i| {
                let t = i as f32 / (count - 1).max(1) as f32;
                GradientStop::new(t, self.points[i.min(self.points.len() - 1)].color)
            })
            .collect();
        LinearGradient::new(angle, stops)
    }

    pub fn eval_at(&self, u: f32, v: f32) -> Color {
        if self.points.is_empty() {
            return Color::TRANSPARENT;
        }
        let falloff = f64::from(
            if self.falloff.is_finite() {
                self.falloff.clamp(MIN_FREEFORM_FALLOFF, MAX_FREEFORM_FALLOFF)
            } else {
                DEFAULT_FREEFORM_FALLOFF
            },
        );
        let mut sum_w = 0.0_f64;
        let mut sum_r = 0.0_f64;
        let mut sum_g = 0.0_f64;
        let mut sum_b = 0.0_f64;
        let mut sum_a = 0.0_f64;
        for pt in &self.points {
            let dx = f64::from(u - pt.pos[0]);
            let dy = f64::from(v - pt.pos[1]);
            let s = f64::from(pt.spread.clamp(0.1, 4.0));
            let d2 = (dx * dx + dy * dy) / (s * s);
            let t = d2 + 1e-4;
            let w = if (falloff - 2.0).abs() <= 1e-6 {
                1.0 / (t * t)
            } else {
                t.powf(-falloff)
            };
            let a = f64::from(pt.color.a.clamp(0.0, 1.0));
            sum_w += w;
            sum_r += w * f64::from(pt.color.r) * a;
            sum_g += w * f64::from(pt.color.g) * a;
            sum_b += w * f64::from(pt.color.b) * a;
            sum_a += w * a;
        }
        if !sum_w.is_finite() || sum_w <= 0.0 {
            return Color::TRANSPARENT;
        }
        let a = (sum_a / sum_w).clamp(0.0, 1.0);
        if a <= 1e-6 {
            return Color::TRANSPARENT;
        }
        Color {
            r: (sum_r / sum_a).clamp(0.0, 1.0) as f32,
            g: (sum_g / sum_a).clamp(0.0, 1.0) as f32,
            b: (sum_b / sum_a).clamp(0.0, 1.0) as f32,
            a: a as f32,
        }
    }

    pub fn with_point_color(&self, index: usize, color: Color) -> Self {
        let mut next = self.clone();
        if let Some(pt) = next.points.get_mut(index) {
            pt.color = color;
        }
        next
    }

    pub fn with_point_pos(&self, index: usize, pos: [f32; 2]) -> Self {
        let mut next = self.clone();
        if let Some(pt) = next.points.get_mut(index) {
            pt.pos = [
                if pos[0].is_finite() { pos[0] } else { 0.5 },
                if pos[1].is_finite() { pos[1] } else { 0.5 },
            ];
        }
        next
    }

    pub fn with_point_spread(&self, index: usize, spread: f32) -> Self {
        let mut next = self.clone();
        if let Some(pt) = next.points.get_mut(index) {
            pt.spread = if spread.is_finite() {
                spread.clamp(0.1, 4.0)
            } else {
                1.0
            };
        }
        next
    }

    pub fn add_point(&self, point: FreeformPoint) -> (Self, usize) {
        if self.points.len() >= MAX_FREEFORM_POINTS {
            return (self.clone(), self.points.len() - 1);
        }
        let mut next = self.clone();
        next.points.push(point.sanitized());
        let idx = next.points.len() - 1;
        (next, idx)
    }

    pub fn add_point_auto(&self) -> (Self, usize) {
        let offset = (self.points.len() as f32 * 0.13).rem_euclid(0.4) - 0.2;
        let pos = [0.5 + offset, 0.5 - offset * 0.7];
        let color = self.eval_at(pos[0], pos[1]);
        self.add_point(FreeformPoint::new(pos, color))
    }

    pub fn remove_point(&self, index: usize) -> (Self, usize) {
        if self.points.len() <= MIN_FREEFORM_POINTS || index >= self.points.len() {
            return (self.clone(), index.min(self.points.len().saturating_sub(1)));
        }
        let mut next = self.clone();
        next.points.remove(index);
        let next_sel = index.min(next.points.len().saturating_sub(1));
        (next, next_sel)
    }

    pub fn to_css(&self) -> String {
        let pts: Vec<String> = self
            .points
            .iter()
            .map(|p| {
                format!(
                    "{} {:.0}% {:.0}%",
                    p.color.to_hex(),
                    p.pos[0] * 100.0,
                    p.pos[1] * 100.0
                )
            })
            .collect();
        format!("freeform({})", pts.join(", "))
    }

    pub fn summary_label(&self) -> String {
        format!("Freeform · {} pts", self.points.len())
    }
}

/// Unified color or gradient fill value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ColorFill {
    Solid(Color),
    LinearGradient(LinearGradient),
    RadialGradient(RadialGradient),
    ConicGradient(ConicGradient),
    DiamondGradient(DiamondGradient),
    FreeformGradient(FreeformGradient),
}

impl Default for ColorFill {
    fn default() -> Self {
        Self::Solid(Color::WHITE)
    }
}

impl From<Color> for ColorFill {
    fn from(color: Color) -> Self {
        Self::Solid(color)
    }
}

impl From<LinearGradient> for ColorFill {
    fn from(gradient: LinearGradient) -> Self {
        Self::LinearGradient(gradient)
    }
}

impl From<RadialGradient> for ColorFill {
    fn from(gradient: RadialGradient) -> Self {
        Self::RadialGradient(gradient)
    }
}

impl From<ConicGradient> for ColorFill {
    fn from(gradient: ConicGradient) -> Self {
        Self::ConicGradient(gradient)
    }
}

impl From<DiamondGradient> for ColorFill {
    fn from(gradient: DiamondGradient) -> Self {
        Self::DiamondGradient(gradient)
    }
}

impl From<FreeformGradient> for ColorFill {
    fn from(gradient: FreeformGradient) -> Self {
        Self::FreeformGradient(gradient)
    }
}

impl ColorFill {
    pub fn solid(color: Color) -> Self {
        Self::Solid(color)
    }

    pub fn linear_gradient(gradient: LinearGradient) -> Self {
        Self::LinearGradient(gradient)
    }

    pub fn radial_gradient(gradient: RadialGradient) -> Self {
        Self::RadialGradient(gradient)
    }

    pub fn conic_gradient(gradient: ConicGradient) -> Self {
        Self::ConicGradient(gradient)
    }

    pub fn diamond_gradient(gradient: DiamondGradient) -> Self {
        Self::DiamondGradient(gradient)
    }

    pub fn freeform_gradient(gradient: FreeformGradient) -> Self {
        Self::FreeformGradient(gradient)
    }

    pub fn is_solid(&self) -> bool {
        matches!(self, Self::Solid(_))
    }

    pub fn is_radial(&self) -> bool {
        matches!(self, Self::RadialGradient(_))
    }

    pub fn is_conic(&self) -> bool {
        matches!(self, Self::ConicGradient(_))
    }

    pub fn is_diamond(&self) -> bool {
        matches!(self, Self::DiamondGradient(_))
    }

    pub fn is_freeform(&self) -> bool {
        matches!(self, Self::FreeformGradient(_))
    }

    pub fn is_gradient(&self) -> bool {
        !self.is_solid()
    }

    pub fn as_solid(&self) -> Option<Color> {
        match self {
            Self::Solid(c) => Some(*c),
            _ => None,
        }
    }

    pub fn as_gradient(&self) -> Option<&LinearGradient> {
        match self {
            Self::LinearGradient(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_radial(&self) -> Option<&RadialGradient> {
        match self {
            Self::RadialGradient(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_conic(&self) -> Option<&ConicGradient> {
        match self {
            Self::ConicGradient(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_diamond(&self) -> Option<&DiamondGradient> {
        match self {
            Self::DiamondGradient(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_freeform(&self) -> Option<&FreeformGradient> {
        match self {
            Self::FreeformGradient(g) => Some(g),
            _ => None,
        }
    }

    pub fn primary_color(&self) -> Color {
        match self {
            Self::Solid(c) => *c,
            Self::LinearGradient(g) => g.stops.first().map(|s| s.color).unwrap_or(Color::WHITE),
            Self::RadialGradient(g) => g.stops.first().map(|s| s.color).unwrap_or(Color::WHITE),
            Self::ConicGradient(g) => g.stops.first().map(|s| s.color).unwrap_or(Color::WHITE),
            Self::DiamondGradient(g) => g.stops.first().map(|s| s.color).unwrap_or(Color::WHITE),
            Self::FreeformGradient(g) => g.points.first().map(|p| p.color).unwrap_or(Color::WHITE),
        }
    }

    pub fn sample(&self, t: f32) -> Color {
        match self {
            Self::Solid(c) => *c,
            Self::LinearGradient(g) => g.sample(t),
            Self::RadialGradient(g) => g.sample(t),
            Self::ConicGradient(g) => g.sample(t),
            Self::DiamondGradient(g) => g.sample(t),
            Self::FreeformGradient(g) => g.eval_at(t, 0.5),
        }
    }

    pub fn to_css(&self) -> String {
        match self {
            Self::Solid(c) => c.to_hex(),
            Self::LinearGradient(g) => g.to_css(),
            Self::RadialGradient(g) => g.to_css(),
            Self::ConicGradient(g) => g.to_css(),
            Self::DiamondGradient(g) => g.to_css(),
            Self::FreeformGradient(g) => g.to_css(),
        }
    }

    pub fn trigger_label(&self) -> String {
        match self {
            Self::Solid(c) => c.to_hex(),
            Self::LinearGradient(g) => format!("Linear {:.0}°", g.angle),
            Self::RadialGradient(g) => format!("Radial {:.0}%", g.radius * 100.0),
            Self::ConicGradient(g) => format!("Conic {:.0}°", g.angle),
            Self::DiamondGradient(g) => format!("Diamond {:.0}%", g.radius * 100.0),
            Self::FreeformGradient(g) => format!("Freeform {} pts", g.points.len()),
        }
    }
}

/// Curated radial gradient presets.
pub fn preset_radial_gradients() -> Vec<RadialGradient> {
    preset_gradients()
        .into_iter()
        .map(|g| RadialGradient::from_linear(&g))
        .collect()
}

/// Curated multi-stop color and opacity gradient presets.
pub fn preset_gradients() -> Vec<LinearGradient> {
    vec![
        // 1. Sunset
        LinearGradient::two_stop(135.0, Color::hex(0xf7995e), Color::hex(0xf38ba8)),
        // 2. Ocean
        LinearGradient::two_stop(135.0, Color::hex(0x56cfe1), Color::hex(0x5a67d8)),
        // 3. Aurora (3-stop)
        LinearGradient::new(
            90.0,
            vec![
                GradientStop::new(0.0, Color::hex(0x5dd39e)),
                GradientStop::new(0.5, Color::hex(0x74c7ec)),
                GradientStop::new(1.0, Color::hex(0xc77dff)),
            ],
        ),
        // 4. Peach Glow
        LinearGradient::two_stop(135.0, Color::hex(0xffbf69), Color::hex(0xff7f6e)),
        // 5. Opacity Fade
        LinearGradient::opacity_fade(180.0, Color::hex(0xf7995e)),
        // 6. Glass Vignette (3-stop opacity)
        LinearGradient::new(
            90.0,
            vec![
                GradientStop::new(0.0, Color::hex(0x89b4fa).with_alpha(0.0)),
                GradientStop::new(0.5, Color::hex(0x89b4fa).with_alpha(0.85)),
                GradientStop::new(1.0, Color::hex(0x89b4fa).with_alpha(0.0)),
            ],
        ),
        // 7. Dark Scrim (opacity)
        LinearGradient::two_stop(
            180.0,
            Color::hex(0x100e1c).with_alpha(0.0),
            Color::hex(0x100e1c).with_alpha(0.92),
        ),
        // 8. Sunset Fade (3-stop color + opacity)
        LinearGradient::new(
            135.0,
            vec![
                GradientStop::new(0.0, Color::hex(0xf7995e).with_alpha(1.0)),
                GradientStop::new(0.55, Color::hex(0xf38ba8).with_alpha(0.75)),
                GradientStop::new(1.0, Color::hex(0x89b4fa).with_alpha(0.10)),
            ],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_stops_and_angle() {
        let empty = LinearGradient::new(-45.0, vec![]);
        assert_eq!(empty.angle, 315.0);
        assert_eq!(empty.stops.len(), MIN_GRADIENT_STOPS);

        let single = LinearGradient::new(720.0, vec![GradientStop::new(0.4, Color::hex(0xf7995e))]);
        assert_eq!(single.angle, 0.0);
        assert_eq!(single.stops.len(), MIN_GRADIENT_STOPS);
        assert_eq!(single.stops[0].position, 0.0);
        assert_eq!(single.stops[1].position, 1.0);

        let unsorted = LinearGradient::new(
            90.0,
            vec![
                GradientStop::new(1.5, Color::BLACK),
                GradientStop::new(-0.2, Color::WHITE),
                GradientStop::new(0.5, Color::hex(0xf7995e)),
            ],
        );
        assert_eq!(unsorted.stops[0].position, 0.0);
        assert_eq!(unsorted.stops[1].position, 0.5);
        assert_eq!(unsorted.stops[2].position, 1.0);

        let capped_input = (0..12)
            .map(|i| GradientStop::new(i as f32 / 11.0, Color::WHITE))
            .collect();
        let capped = LinearGradient::new(0.0, capped_input);
        assert_eq!(capped.stops.len(), MAX_GRADIENT_STOPS);
    }

    #[test]
    fn sample_interpolates_rgb_and_alpha() {
        let grad = LinearGradient::new(
            90.0,
            vec![
                GradientStop::new(0.0, Color::rgba8(200, 100, 0, 1.0)),
                GradientStop::new(0.5, Color::rgba8(100, 200, 100, 0.5)),
                GradientStop::new(1.0, Color::rgba8(0, 100, 200, 0.0)),
            ],
        );
        let mid_left = grad.sample(0.25);
        assert!((mid_left.a - 0.75).abs() < 1e-4);
        assert!((mid_left.r - (150.0 / 255.0)).abs() < 1e-3);

        let mid_right = grad.sample(0.75);
        assert!((mid_right.a - 0.25).abs() < 1e-4);
        assert!((mid_right.b - (150.0 / 255.0)).abs() < 1e-3);
    }

    #[test]
    fn move_add_remove_and_reverse_preserve_invariants() {
        let base = LinearGradient::new(
            90.0,
            vec![
                GradientStop::new(0.1, Color::hex(0xff0000)),
                GradientStop::new(0.5, Color::hex(0x00ff00)),
                GradientStop::new(0.9, Color::hex(0x0000ff)),
            ],
        );

        // Moving stop 0 past stop 1 and stop 2 updates tracked index cleanly
        let (moved, idx) = base.move_stop(0, 0.95);
        assert_eq!(idx, 2);
        assert_eq!(moved.stops[2].color, Color::hex(0xff0000));
        assert!((moved.stops[2].position - 0.95).abs() < 1e-5);

        // Add up to MAX_GRADIENT_STOPS and guard against exceeding it
        let mut g = base.clone();
        while g.stops.len() < MAX_GRADIENT_STOPS {
            let (next, _) = g.add_stop_midpoint(0);
            g = next;
        }
        assert_eq!(g.stops.len(), MAX_GRADIENT_STOPS);
        let (still_capped, _) = g.add_stop_at(0.33);
        assert_eq!(still_capped.stops.len(), MAX_GRADIENT_STOPS);

        // Remove down to MIN_GRADIENT_STOPS and guard below MIN_GRADIENT_STOPS
        let (two, sel) = base.remove_stop(1);
        assert_eq!(two.stops.len(), MIN_GRADIENT_STOPS);
        assert_eq!(sel, 1);
        let (still_two, _) = two.remove_stop(0);
        assert_eq!(still_two.stops.len(), MIN_GRADIENT_STOPS);

        // Reverse flips stop positions
        let rev = base.reversed();
        assert!((rev.stops[0].position - 0.1).abs() < 1e-5);
        assert_eq!(rev.stops[0].color, Color::hex(0x0000ff));
        assert_eq!(rev.stops[2].color, Color::hex(0xff0000));
    }

    #[test]
    fn css_and_json_round_trip() {
        let g = LinearGradient::new(
            135.0,
            vec![
                GradientStop::new(0.0, Color::hex(0xf7995e)),
                GradientStop::new(0.55, Color::hex(0xf38ba8).with_alpha(0.8)),
                GradientStop::new(1.0, Color::hex(0x89b4fa).with_alpha(0.0)),
            ],
        );
        assert_eq!(
            g.to_css(),
            "linear-gradient(135deg, #f7995e 0%, #f38ba8cc 55%, #89b4fa00 100%)"
        );

        let fill = ColorFill::LinearGradient(g);
        assert_eq!(fill.trigger_label(), "Linear 135°");

        let json = serde_json::to_string(&fill).unwrap();
        let parsed: ColorFill = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, fill);
    }

    #[test]
    fn presets_are_valid() {
        let presets = preset_gradients();
        assert_eq!(presets.len(), 8);
        for g in presets {
            assert!(g.stops.len() >= MIN_GRADIENT_STOPS);
            assert!(g.stops.len() <= MAX_GRADIENT_STOPS);
        }
    }

    #[test]
    fn radial_gradient_spread_editing_css_and_serde_work() {
        let base = RadialGradient::two_stop(Color::hex(0xff0000), Color::hex(0x0000ff));
        assert_eq!(base.center, [0.5, 0.5]);
        assert_eq!(base.radius, 0.5);
        assert_eq!(base.sample(1.5), base.sample(1.0)); // Pad

        let repeated = base.with_spread(GradientSpread::Repeat);
        let r_mid = repeated.sample(1.5);
        assert!((r_mid.r - r_mid.b).abs() < 0.05);

        let reflected = base.with_spread(GradientSpread::Reflect);
        let refl_1 = reflected.sample(1.0);
        let refl_2 = reflected.sample(2.0);
        assert!((refl_1.b - 1.0).abs() < 0.01);
        assert!((refl_2.r - 1.0).abs() < 0.01);

        let (added, idx) = base.add_stop_midpoint(0);
        assert_eq!(added.stops.len(), 3);
        assert_eq!(idx, 1);
        let (removed, _) = added.remove_stop(1);
        assert_eq!(removed.stops.len(), 2);

        let fill = ColorFill::RadialGradient(reflected);
        assert!(fill.is_radial());
        assert!(fill.is_gradient());
        assert_eq!(fill.trigger_label(), "Radial 50%");
        assert!(fill.to_css().starts_with("radial-gradient("));
        let json = serde_json::to_string(&fill).unwrap();
        let parsed: ColorFill = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, fill);
    }

    #[test]
    fn conic_diamond_and_freeform_theme_fills_work() {
        let conic = ConicGradient::new(
            [0.5, 0.5],
            0.0,
            vec![
                GradientStop::new(0.0, Color::hex(0xff0000)),
                GradientStop::new(0.5, Color::hex(0x0000ff)),
                GradientStop::new(1.0, Color::hex(0xff0000)),
            ],
        );
        assert!(conic.eval_at(1.0, 0.5).r > 0.95);
        assert!(conic.eval_at(0.0, 0.5).b > 0.95);
        assert!(ColorFill::ConicGradient(conic.clone()).is_conic());

        let diamond = DiamondGradient::new(
            [0.5, 0.5],
            0.5,
            0.0,
            vec![
                GradientStop::new(0.0, Color::hex(0x00ff00)),
                GradientStop::new(1.0, Color::hex(0x0000ff)),
            ],
        );
        assert!(diamond.eval_at(0.5, 0.5).g > 0.95);
        assert!(diamond.eval_at(1.0, 0.5).b > 0.95);
        assert!(ColorFill::DiamondGradient(diamond).is_diamond());

        let ff = FreeformGradient::default_four_corner();
        let (ff2, idx) = ff.add_point_auto();
        assert_eq!(ff2.points.len(), 5);
        assert_eq!(idx, 4);
        let (ff3, _) = ff2.remove_point(idx);
        assert_eq!(ff3.points.len(), 4);
        assert!(ColorFill::FreeformGradient(ff3).is_freeform());

        // Falloff clamps to valid range and is preserved across point edits.
        let soft = FreeformGradient::new(vec![
            FreeformPoint::new([0.1, 0.5], Color::hex(0xff0000)),
            FreeformPoint::new([0.9, 0.5], Color::hex(0x0000ff)),
        ])
        .with_falloff(0.8);
        assert!((soft.falloff - 0.8).abs() < 1e-5);
        assert!((soft.with_falloff(99.0).falloff - MAX_FREEFORM_FALLOFF).abs() < 1e-5);
        assert!((soft.with_falloff(0.01).falloff - MIN_FREEFORM_FALLOFF).abs() < 1e-5);
        let (soft_added, _) = soft.add_point_auto();
        assert!((soft_added.falloff - 0.8).abs() < 1e-5);
        let sharp = soft.with_falloff(4.5);
        assert!(soft.eval_at(0.25, 0.5).b > sharp.eval_at(0.25, 0.5).b);
    }
}
