//! Shared smooth camera motion controller for Bookmarks, Assets focus,
//! Focus Selection (`F` / restore), and continuous Live AI Follow.
//!
//! Uses an exact analytical Critically-Damped Spring (`smooth_damp`) for pan
//! and logarithmic-space zoom so glides ease in and out smoothly without
//! overshoot, and curve continuously when redirected mid-flight. Controlled by
//! `AppConfig::camera_smoothness` (`0.0` = instant, `1.0` = cinematic), honors
//! `MotionPreference::Reduced`, and cancels immediately on any manual pan/zoom.

use std::time::{Duration, Instant};

use duckx_core::{Aabb, Vec2, Viewport};
use gpui::Context;
use gpui_duckx::MotionPreference;

use super::Editor;

const CAMERA_FRAME_INTERVAL: Duration = Duration::from_millis(16);
const PAN_SETTLE_PX: f32 = 0.35;
const PAN_SETTLE_VEL_PX: f32 = 12.0;
const ZOOM_SETTLE_REL: f32 = 0.002;
const ZOOM_SETTLE_LOG_VEL: f32 = 0.05;
const INSTANT_SMOOTHNESS_THRESHOLD: f32 = 0.005;
const FOLLOW_SMOOTH_TIME_MULT: f32 = 1.25;

/// Converts user `camera_smoothness` (`0.0..=1.0`) to a critically-damped spring
/// `smooth_time` in seconds (`0.0` means instant jump).
pub(crate) fn smoothness_to_smooth_time(smoothness: f32) -> f32 {
    let t = if smoothness.is_finite() {
        smoothness.clamp(0.0, 1.0)
    } else {
        gpui_duckx::DEFAULT_CAMERA_SMOOTHNESS
    };
    if t <= INSTANT_SMOOTHNESS_THRESHOLD {
        0.0
    } else {
        // 0.04s (ultra-snappy) -> ~0.14s (default 0.50 smooth) -> 0.30s (cinematic 1.00)
        0.04 + 0.26 * t.powf(1.35)
    }
}

/// Advances a scalar value along an exact critically-damped spring (`y'' + 2ωy' + ω²y = 0`).
pub(crate) fn smooth_damp_scalar(
    current: f32,
    target: f32,
    velocity: &mut f32,
    smooth_time: f32,
    dt: f32,
) -> f32 {
    if smooth_time <= 1e-4 {
        *velocity = 0.0;
        return target;
    }
    if dt <= 0.0 {
        return current;
    }
    let omega = 2.0 / smooth_time;
    let x = omega * dt;
    let exp = (-x).exp();
    let change = current - target;
    let temp = (*velocity + omega * change) * dt;
    *velocity = (*velocity - omega * temp) * exp;
    target + (change + temp) * exp
}

/// Advances a world-space pan position along a critically-damped spring.
pub(crate) fn smooth_damp_vec2(
    current: Vec2,
    target: Vec2,
    velocity: &mut Vec2,
    smooth_time: f32,
    dt: f32,
) -> Vec2 {
    let mut vx = velocity.x;
    let mut vy = velocity.y;
    let x = smooth_damp_scalar(current.x, target.x, &mut vx, smooth_time, dt);
    let y = smooth_damp_scalar(current.y, target.y, &mut vy, smooth_time, dt);
    *velocity = Vec2::new(vx, vy);
    Vec2::new(x, y)
}

/// Logarithmically advances camera zoom along a critically-damped spring
/// so perceptual zoom speed stays constant across zoom levels.
pub(crate) fn smooth_damp_zoom(
    current: f32,
    target: f32,
    log_velocity: &mut f32,
    smooth_time: f32,
    dt: f32,
) -> f32 {
    let c = current.max(1e-4);
    let t = target.max(1e-4);
    if smooth_time <= 1e-4 {
        *log_velocity = 0.0;
        return t;
    }
    smooth_damp_scalar(c.ln(), t.ln(), log_velocity, smooth_time, dt).exp()
}

pub(crate) struct CameraMotionState {
    target_pan: Option<Vec2>,
    target_zoom: Option<f32>,
    pan_velocity: Vec2,
    zoom_log_velocity: f32,
    follow_pan_velocity: Vec2,
    smooth_time: f32,
    pump_active: bool,
    pump_gen: u64,
    last_tick_at: Instant,
}

impl Default for CameraMotionState {
    fn default() -> Self {
        Self::new()
    }
}

impl CameraMotionState {
    pub(crate) fn new() -> Self {
        Self {
            target_pan: None,
            target_zoom: None,
            pan_velocity: Vec2::ZERO,
            zoom_log_velocity: 0.0,
            follow_pan_velocity: Vec2::ZERO,
            smooth_time: smoothness_to_smooth_time(gpui_duckx::DEFAULT_CAMERA_SMOOTHNESS),
            pump_active: false,
            pump_gen: 0,
            last_tick_at: Instant::now(),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.target_pan = None;
        self.target_zoom = None;
        self.pan_velocity = Vec2::ZERO;
        self.zoom_log_velocity = 0.0;
        self.follow_pan_velocity = Vec2::ZERO;
        self.pump_gen = self.pump_gen.wrapping_add(1);
        self.pump_active = false;
    }

    pub(crate) fn reset_follow_velocity(&mut self) {
        self.follow_pan_velocity = Vec2::ZERO;
    }

    pub(crate) fn is_active(&self) -> bool {
        self.target_pan.is_some() || self.target_zoom.is_some()
    }

    pub(crate) fn set_target(
        &mut self,
        pan: Option<Vec2>,
        zoom: Option<f32>,
        smooth_time: f32,
        now: Instant,
    ) {
        let was_active = self.is_active();
        if !was_active || pan.is_none() {
            self.pan_velocity = Vec2::ZERO;
        }
        if !was_active || zoom.is_none() {
            self.zoom_log_velocity = 0.0;
        }
        self.target_pan = pan;
        self.target_zoom = zoom;
        self.smooth_time = smooth_time.max(0.0);
        self.last_tick_at = now;
    }

    pub(crate) fn step_follow_pan(
        &mut self,
        current: Vec2,
        target: Vec2,
        smooth_time: f32,
        dt: f32,
    ) -> Vec2 {
        if smooth_time <= 1e-4 {
            self.follow_pan_velocity = Vec2::ZERO;
            return target;
        }
        smooth_damp_vec2(
            current,
            target,
            &mut self.follow_pan_velocity,
            smooth_time * FOLLOW_SMOOTH_TIME_MULT,
            dt,
        )
    }

    /// Advances active pan/zoom targets on `viewport`.
    /// Returns `true` while still animating, `false` once settled or idle.
    pub(crate) fn tick(&mut self, viewport: &mut Viewport, now: Instant) -> bool {
        if !self.is_active() {
            return false;
        }
        let dt = now
            .saturating_duration_since(self.last_tick_at)
            .as_secs_f32()
            .clamp(0.0, 0.1);
        self.last_tick_at = now;

        let mut keep_going = false;

        if let Some(target_zoom) = self.target_zoom {
            if self.smooth_time <= 1e-4 {
                viewport.set_zoom(target_zoom);
                self.target_zoom = None;
                self.zoom_log_velocity = 0.0;
            } else {
                let cur_zoom = viewport.zoom();
                let next_zoom = smooth_damp_zoom(
                    cur_zoom,
                    target_zoom,
                    &mut self.zoom_log_velocity,
                    self.smooth_time,
                    dt,
                );
                let rel_err = ((target_zoom - next_zoom) / target_zoom.max(1e-4)).abs();
                if rel_err <= ZOOM_SETTLE_REL && self.zoom_log_velocity.abs() <= ZOOM_SETTLE_LOG_VEL
                {
                    viewport.set_zoom(target_zoom);
                    self.target_zoom = None;
                    self.zoom_log_velocity = 0.0;
                } else {
                    viewport.set_zoom(next_zoom);
                    keep_going = true;
                }
            }
        }

        if let Some(target_pan) = self.target_pan {
            if self.smooth_time <= 1e-4 {
                viewport.set_pan(target_pan);
                self.target_pan = None;
                self.pan_velocity = Vec2::ZERO;
            } else {
                let cur_pan = viewport.pan();
                let next_pan = smooth_damp_vec2(
                    cur_pan,
                    target_pan,
                    &mut self.pan_velocity,
                    self.smooth_time,
                    dt,
                );
                let zoom = viewport.zoom().max(1e-4);
                let screen_err =
                    ((target_pan.x - next_pan.x) * zoom).hypot((target_pan.y - next_pan.y) * zoom);
                let screen_speed =
                    (self.pan_velocity.x * zoom).hypot(self.pan_velocity.y * zoom);
                if screen_err <= PAN_SETTLE_PX && screen_speed <= PAN_SETTLE_VEL_PX {
                    viewport.set_pan(target_pan);
                    self.target_pan = None;
                    self.pan_velocity = Vec2::ZERO;
                } else {
                    viewport.set_pan(next_pan);
                    keep_going = true;
                }
            }
        }

        keep_going
    }
}

impl Editor {
    /// Cancels both one-shot camera glides (Bookmarks/Assets/Focus) and continuous Live AI Follow.
    pub(crate) fn cancel_camera_motion(&mut self) {
        self.camera_motion.reset();
        self.live_bridge.disengage_follow();
    }

    /// Smoothly glides the viewport camera toward `target_pan` and/or `target_zoom`.
    /// Falls back to an instant jump when `MotionPreference::Reduced` or `camera_smoothness == 0`.
    pub(crate) fn animate_camera_to(
        &mut self,
        target_pan: Option<Vec2>,
        target_zoom: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        if target_pan.is_none() && target_zoom.is_none() {
            return;
        }
        self.live_bridge.disengage_follow();

        let reduced =
            cx.reduce_motion() || self.themes.motion_preference == MotionPreference::Reduced;
        let smooth_time = if reduced {
            0.0
        } else {
            smoothness_to_smooth_time(self.themes.camera_smoothness)
        };

        if smooth_time <= 1e-4 {
            self.camera_motion.reset();
            let vp = self.session.context_mut().viewport_mut();
            if let Some(zoom) = target_zoom {
                vp.set_zoom(zoom);
            }
            if let Some(pan) = target_pan {
                vp.set_pan(pan);
            }
            if target_zoom.is_some() {
                self.note_zoom_interaction(cx);
            }
            cx.notify();
            return;
        }

        let now = Instant::now();
        self.camera_motion
            .set_target(target_pan, target_zoom, smooth_time, now);
        if target_zoom.is_some() {
            self.note_zoom_interaction(cx);
        }
        self.ensure_camera_motion_pump(cx);
        cx.notify();
    }

    /// Smoothly zooms and pans the camera to frame `bounds` using `fill_ratio`.
    pub(crate) fn animate_camera_fit_bounds(
        &mut self,
        bounds: Aabb,
        fill_ratio: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut target_vp = self.session.context().viewport();
        if !target_vp.fit_bounds(bounds, fill_ratio) {
            return false;
        }
        self.animate_camera_to(Some(target_vp.pan()), Some(target_vp.zoom()), cx);
        true
    }

    fn ensure_camera_motion_pump(&mut self, cx: &mut Context<Self>) {
        if self.camera_motion.pump_active {
            return;
        }
        self.camera_motion.pump_active = true;
        self.camera_motion.pump_gen = self.camera_motion.pump_gen.wrapping_add(1);
        let pump_gen = self.camera_motion.pump_gen;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CAMERA_FRAME_INTERVAL).await;
                let keep_going = this.update(cx, |this, cx| {
                    if this.camera_motion.pump_gen != pump_gen {
                        return false;
                    }
                    let had_zoom = this.camera_motion.target_zoom.is_some();
                    let still_moving = this
                        .camera_motion
                        .tick(this.session.context_mut().viewport_mut(), Instant::now());
                    if had_zoom {
                        this.note_zoom_interaction(cx);
                    }
                    if !still_moving {
                        this.camera_motion.pump_active = false;
                    }
                    cx.notify();
                    still_moving
                });
                match keep_going {
                    Ok(true) => continue,
                    _ => break,
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_motion_eases_pan_and_zoom_logarithmically_and_settles() {
        let mut vp = Viewport::new(Vec2::new(1000.0, 800.0));
        vp.set_pan(Vec2::ZERO);
        vp.set_zoom(1.0);

        let mut motion = CameraMotionState::new();
        let t0 = Instant::now();
        let target_pan = Vec2::new(400.0, -200.0);
        let target_zoom = 2.5;
        let smooth_time = smoothness_to_smooth_time(0.5);
        motion.set_target(Some(target_pan), Some(target_zoom), smooth_time, t0);

        let mut now = t0;
        let mut prev_pan_x = vp.pan().x;
        let mut prev_zoom = vp.zoom();
        let mut settled = false;

        for _ in 0..120 {
            now += Duration::from_millis(16);
            let more = motion.tick(&mut vp, now);
            assert!(vp.pan().x >= prev_pan_x);
            assert!(vp.pan().x <= target_pan.x + 1e-3);
            assert!(vp.zoom() >= prev_zoom);
            assert!(vp.zoom() <= target_zoom + 1e-3);
            prev_pan_x = vp.pan().x;
            prev_zoom = vp.zoom();
            if !more {
                settled = true;
                break;
            }
        }

        assert!(settled, "camera motion should settle cleanly");
        assert!((vp.pan().x - target_pan.x).abs() < 1e-3);
        assert!((vp.pan().y - target_pan.y).abs() < 1e-3);
        assert!((vp.zoom() - target_zoom).abs() < 1e-3);
        assert!(!motion.is_active());
    }

    #[test]
    fn smoothness_zero_snaps_instantly() {
        let mut vp = Viewport::new(Vec2::new(1000.0, 800.0));
        vp.set_pan(Vec2::ZERO);
        vp.set_zoom(1.0);

        let mut motion = CameraMotionState::new();
        let t0 = Instant::now();
        let target_pan = Vec2::new(320.0, -140.0);
        motion.set_target(
            Some(target_pan),
            Some(2.0),
            smoothness_to_smooth_time(0.0),
            t0,
        );

        let more = motion.tick(&mut vp, t0 + Duration::from_millis(16));
        assert!(!more);
        assert_eq!(vp.pan(), target_pan);
        assert_eq!(vp.zoom(), 2.0);
        assert!(!motion.is_active());
    }

    #[test]
    fn cinematic_smoothness_moves_slower_than_snappy() {
        let t0 = Instant::now();
        let mut vp_snappy = Viewport::new(Vec2::new(1000.0, 800.0));
        let mut vp_cinematic = Viewport::new(Vec2::new(1000.0, 800.0));
        let mut snappy = CameraMotionState::new();
        let mut cinematic = CameraMotionState::new();
        let target = Vec2::new(500.0, 0.0);

        snappy.set_target(Some(target), None, smoothness_to_smooth_time(0.2), t0);
        cinematic.set_target(Some(target), None, smoothness_to_smooth_time(1.0), t0);

        let mut now = t0;
        for _ in 0..5 {
            now += Duration::from_millis(16);
            snappy.tick(&mut vp_snappy, now);
            cinematic.tick(&mut vp_cinematic, now);
        }

        assert!(vp_snappy.pan().x > vp_cinematic.pan().x);
    }

    #[test]
    fn retargeting_mid_flight_preserves_velocity_and_settles() {
        let mut vp = Viewport::new(Vec2::new(1000.0, 800.0));
        let mut motion = CameraMotionState::new();
        let t0 = Instant::now();
        let smooth_time = smoothness_to_smooth_time(0.5);

        motion.set_target(Some(Vec2::new(400.0, 0.0)), None, smooth_time, t0);
        let mut now = t0;
        for _ in 0..6 {
            now += Duration::from_millis(16);
            motion.tick(&mut vp, now);
        }
        let vel_before = motion.pan_velocity;
        assert!(vel_before.x > 0.0);

        let new_target = Vec2::new(200.0, 300.0);
        motion.set_target(Some(new_target), None, smooth_time, now);
        assert_eq!(motion.pan_velocity, vel_before);

        let mut settled = false;
        for _ in 0..160 {
            now += Duration::from_millis(16);
            if !motion.tick(&mut vp, now) {
                settled = true;
                break;
            }
        }
        assert!(settled);
        assert!((vp.pan().x - new_target.x).abs() < 1e-3);
        assert!((vp.pan().y - new_target.y).abs() < 1e-3);
    }

    #[test]
    fn camera_motion_cancel_stops_immediately() {
        let mut vp = Viewport::new(Vec2::new(1000.0, 800.0));
        let mut motion = CameraMotionState::new();
        let t0 = Instant::now();
        motion.set_target(
            Some(Vec2::new(500.0, 300.0)),
            Some(2.0),
            smoothness_to_smooth_time(0.5),
            t0,
        );

        let t1 = t0 + Duration::from_millis(16);
        assert!(motion.tick(&mut vp, t1));
        let snapped_pan = vp.pan();
        let snapped_zoom = vp.zoom();

        motion.reset();
        assert!(!motion.is_active());
        assert_eq!(motion.pan_velocity, Vec2::ZERO);
        assert_eq!(motion.zoom_log_velocity, 0.0);
        assert!(!motion.tick(&mut vp, t1 + Duration::from_millis(64)));
        assert_eq!(vp.pan(), snapped_pan);
        assert_eq!(vp.zoom(), snapped_zoom);
    }
}
