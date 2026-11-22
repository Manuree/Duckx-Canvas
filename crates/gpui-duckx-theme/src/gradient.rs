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

/// Unified color or gradient fill value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ColorFill {
    Solid(Color),
    LinearGradient(LinearGradient),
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

impl ColorFill {
    pub fn solid(color: Color) -> Self {
        Self::Solid(color)
    }

    pub fn linear_gradient(gradient: LinearGradient) -> Self {
        Self::LinearGradient(gradient)
    }

    pub fn is_solid(&self) -> bool {
        matches!(self, Self::Solid(_))
    }

    pub fn is_gradient(&self) -> bool {
        matches!(self, Self::LinearGradient(_))
    }

    pub fn as_solid(&self) -> Option<Color> {
        match self {
            Self::Solid(c) => Some(*c),
            Self::LinearGradient(_) => None,
        }
    }

    pub fn as_gradient(&self) -> Option<&LinearGradient> {
        match self {
            Self::Solid(_) => None,
            Self::LinearGradient(g) => Some(g),
        }
    }

    pub fn primary_color(&self) -> Color {
        match self {
            Self::Solid(c) => *c,
            Self::LinearGradient(g) => g.stops.first().map(|s| s.color).unwrap_or(Color::WHITE),
        }
    }

    pub fn sample(&self, t: f32) -> Color {
        match self {
            Self::Solid(c) => *c,
            Self::LinearGradient(g) => g.sample(t),
        }
    }

    pub fn to_css(&self) -> String {
        match self {
            Self::Solid(c) => c.to_hex(),
            Self::LinearGradient(g) => g.to_css(),
        }
    }

    pub fn trigger_label(&self) -> String {
        match self {
            Self::Solid(c) => c.to_hex(),
            Self::LinearGradient(g) => format!("Linear {:.0}°", g.angle),
        }
    }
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
}
