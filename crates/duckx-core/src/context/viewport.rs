//! Pan, zoom, and world ↔ screen mapping (ROADMAP 2.3).
//!
//! `pan` is the world point at the center of the screen. `zoom` is screen
//! pixels per world unit. The camera itself does not rotate.

use crate::math::{Aabb, Affine2, Vec2};

const MIN_ZOOM: f32 = 0.01;
const MAX_ZOOM: f32 = 256.0;

/// Camera for one view of the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pan: Vec2,
    zoom: f32,
    screen_size: Vec2,
}

impl Viewport {
    pub fn new(screen_size: Vec2) -> Self {
        Self {
            pan: Vec2::ZERO,
            zoom: 1.0,
            screen_size: sanitize_screen(screen_size),
        }
    }

    pub fn pan(self) -> Vec2 {
        self.pan
    }

    pub fn zoom(self) -> f32 {
        self.zoom
    }

    pub fn screen_size(self) -> Vec2 {
        self.screen_size
    }

    pub fn center(self) -> Vec2 {
        Vec2::new(self.screen_size.x * 0.5, self.screen_size.y * 0.5)
    }

    pub fn set_screen_size(&mut self, screen_size: Vec2) {
        self.screen_size = sanitize_screen(screen_size);
    }

    /// Sets the world point at the center of the screen, ignoring non-finite components.
    pub fn set_pan(&mut self, pan: Vec2) {
        self.pan = Vec2::new(finite_or(pan.x, self.pan.x), finite_or(pan.y, self.pan.y));
    }

    /// Sets camera zoom directly, ignoring non-finite values and clamping to supported bounds.
    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = clamp_zoom(zoom);
    }

    /// Zooms and pans so `bounds` fills `fill_ratio` of the screen and stays centered.
    ///
    /// Returns false when the bounds or the screen have no usable area.
    pub fn fit_bounds(&mut self, bounds: Aabb, fill_ratio: f32) -> bool {
        let width = bounds.width();
        let height = bounds.height();
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return false;
        }
        let fill = if fill_ratio.is_finite() {
            fill_ratio.clamp(0.05, 1.0)
        } else {
            1.0
        };
        let avail_w = self.screen_size.x * fill;
        let avail_h = self.screen_size.y * fill;
        if avail_w <= 0.0 || avail_h <= 0.0 {
            return false;
        }
        self.set_zoom((avail_w / width.max(1.0)).min(avail_h / height.max(1.0)));
        self.set_pan(Vec2::new(
            (bounds.min.x + bounds.max.x) * 0.5,
            (bounds.min.y + bounds.max.y) * 0.5,
        ));
        true
    }

    /// Restores a camera from legacy v4 coordinates (`screen = world * zoom + legacy_screen_pan`).
    pub fn set_from_legacy(&mut self, legacy_screen_pan: Vec2, zoom: f32) {
        let clamped_zoom = clamp_zoom(zoom);
        self.zoom = clamped_zoom;
        if !legacy_screen_pan.x.is_finite() || !legacy_screen_pan.y.is_finite() {
            return;
        }
        let center = if self.screen_size.x > 2.0 && self.screen_size.y > 2.0 {
            self.center()
        } else {
            Vec2::new(600.0, 400.0)
        };
        let world_center = Vec2::new(
            (center.x - legacy_screen_pan.x) / clamped_zoom,
            (center.y - legacy_screen_pan.y) / clamped_zoom,
        );
        self.set_pan(world_center);
    }

    /// Moves the camera by a screen-pixel drag.
    ///
    /// A positive `screen_delta` keeps content under the pointer: the world
    /// point that was on screen moves by that same pixel amount.
    pub fn pan_by_screen(&mut self, screen_delta: Vec2) {
        self.pan.x -= screen_delta.x / self.zoom;
        self.pan.y -= screen_delta.y / self.zoom;
    }

    /// Sets zoom while keeping the world point under `screen_point` fixed.
    pub fn zoom_at(&mut self, screen_point: Vec2, zoom: f32) {
        let world = self.screen_to_world(screen_point);
        self.zoom = clamp_zoom(zoom);
        let center = self.center();
        self.pan = Vec2::new(
            world.x - (screen_point.x - center.x) / self.zoom,
            world.y - (screen_point.y - center.y) / self.zoom,
        );
    }

    pub fn world_to_screen(self, world: Vec2) -> Vec2 {
        self.world_to_screen_affine().apply(world)
    }

    pub fn screen_to_world(self, screen: Vec2) -> Vec2 {
        let center = self.center();
        Vec2::new(
            (screen.x - center.x) / self.zoom + self.pan.x,
            (screen.y - center.y) / self.zoom + self.pan.y,
        )
    }

    /// World-space bounds of the screen. Pan queries use this as the viewport.
    pub fn world_bounds(self) -> Aabb {
        Aabb::from_points([
            self.screen_to_world(Vec2::ZERO),
            self.screen_to_world(self.screen_size),
        ])
        .unwrap_or(Aabb {
            min: self.pan,
            max: self.pan,
        })
    }

    pub fn world_to_screen_affine(self) -> Affine2 {
        let center = self.center();
        Affine2 {
            scale: Vec2::new(self.zoom, self.zoom),
            translation: Vec2::new(
                center.x - self.pan.x * self.zoom,
                center.y - self.pan.y * self.zoom,
            ),
        }
    }
}

impl Default for Viewport {
    fn default() -> Self {
        Self::new(Vec2::new(1280.0, 720.0))
    }
}

fn sanitize_screen(size: Vec2) -> Vec2 {
    Vec2::new(finite_or(size.x, 1.0), finite_or(size.y, 1.0))
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec2, b: Vec2) {
        assert!((a.x - b.x).abs() < 1e-4, "{a} != {b}");
        assert!((a.y - b.y).abs() < 1e-4, "{a} != {b}");
    }

    #[test]
    fn world_and_screen_round_trip_after_pan_and_zoom() {
        let mut view = Viewport::new(Vec2::new(800.0, 600.0));
        let world = Vec2::new(12.5, -4.0);
        let screen = view.world_to_screen(world);
        near(view.screen_to_world(screen), world);
        assert_eq!(
            view.world_to_screen_affine().apply(world),
            view.world_to_screen(world)
        );
        let bounds = view.world_bounds();
        assert_eq!(bounds.min, Vec2::new(-400.0, -300.0));
        assert_eq!(bounds.max, Vec2::new(400.0, 300.0));

        let delta = Vec2::new(30.0, -10.0);
        view.pan_by_screen(delta);
        near(
            view.world_to_screen(world),
            Vec2::new(screen.x + delta.x, screen.y + delta.y),
        );
        near(view.screen_to_world(view.world_to_screen(world)), world);
        let panned = view.world_bounds();
        near(panned.min, Vec2::new(-430.0, -290.0));
        near(panned.max, Vec2::new(370.0, 310.0));

        let cursor = Vec2::new(100.0, 80.0);
        let under_cursor = view.screen_to_world(cursor);
        view.zoom_at(cursor, 2.5);
        assert_eq!(view.zoom(), 2.5);
        near(view.screen_to_world(cursor), under_cursor);
        near(view.screen_to_world(view.world_to_screen(world)), world);
    }

    #[test]
    fn zoom_clamps_to_a_usable_range() {
        let mut view = Viewport::new(Vec2::new(100.0, 100.0));
        view.zoom_at(Vec2::ZERO, 0.0);
        assert_eq!(view.zoom(), MIN_ZOOM);
        view.zoom_at(Vec2::ZERO, 10_000.0);
        assert_eq!(view.zoom(), MAX_ZOOM);
    }

    #[test]
    fn fit_bounds_fills_ratio_and_centers() {
        let mut view = Viewport::new(Vec2::new(1000.0, 1000.0));
        view.set_zoom(2.0);
        let bounds = Aabb {
            min: Vec2::new(100.0, 200.0),
            max: Vec2::new(200.0, 300.0),
        };
        assert!(view.fit_bounds(bounds, 0.8));
        assert!((view.zoom() - 8.0).abs() < 0.01);
        near(view.pan(), Vec2::new(150.0, 250.0));
        near(view.world_to_screen(view.pan()), view.center());
    }

    #[test]
    fn set_pan_centers_world_point_and_ignores_non_finite() {
        let mut view = Viewport::new(Vec2::new(800.0, 600.0));
        view.set_pan(Vec2::new(120.0, -45.0));
        near(view.world_to_screen(Vec2::new(120.0, -45.0)), view.center());

        view.set_pan(Vec2::new(f32::NAN, 90.0));
        assert_eq!(view.pan(), Vec2::new(120.0, 90.0));
    }

    #[test]
    fn set_from_legacy_matches_legacy_screen_projection() {
        let mut view = Viewport::new(Vec2::new(1200.0, 800.0));
        let legacy_pan = Vec2::new(-12.5, 48.0);
        let legacy_zoom = 0.85;
        view.set_from_legacy(legacy_pan, legacy_zoom);
        assert_eq!(view.zoom(), legacy_zoom);

        let world = Vec2::new(340.0, -120.0);
        let expected_screen = Vec2::new(
            world.x * legacy_zoom + legacy_pan.x,
            world.y * legacy_zoom + legacy_pan.y,
        );
        near(view.world_to_screen(world), expected_screen);
    }
}
