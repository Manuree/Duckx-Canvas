//! Scalar helpers shared by every basis. Quintic fade is the lattice interpolant.

/// Largest lattice period that is still an exact `f32` integer and keeps `6 * period` inside `i32`.
pub(crate) const MAX_PERIOD: u32 = 1 << 23;

#[inline]
pub(crate) fn sanitize_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[inline]
pub(crate) fn fade_quintic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
pub(crate) fn fade_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Polynomial smooth minimum. `k <= 0` falls back to `min`.
#[inline]
pub(crate) fn smin_poly(a: f32, b: f32, k: f32) -> f32 {
    if !k.is_finite() || k <= 0.0 {
        return a.min(b);
    }
    let h = ((k - (a - b).abs()) / k).max(0.0);
    a.min(b) - h * h * k * 0.25
}

/// Euclidean modulo. `period` is at least 1.
#[inline]
pub(crate) fn wrap_period_i32(v: i32, period: u32) -> i32 {
    debug_assert!(period > 0);
    v.rem_euclid(period as i32)
}

#[inline]
pub(crate) fn wrap_index(i: i32, period: Option<u32>) -> i32 {
    match period {
        Some(p) => wrap_period_i32(i, p),
        None => i,
    }
}

#[inline]
pub(crate) fn floor_i32(v: f32) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    v.floor() as i32
}

/// Fractional part in `[0, 1)` when `i` is `floor(v)`.
#[inline]
pub(crate) fn frac_part(v: f32, i: i32) -> f32 {
    let f = v - i as f32;
    if (0.0..1.0).contains(&f) { f } else { 0.0 }
}

#[inline]
pub(crate) fn to_unit_signed(n: f32, bound: f32) -> f32 {
    if !n.is_finite() || !bound.is_finite() || bound <= 0.0 {
        return 0.5;
    }
    ((n / bound) * 0.5 + 0.5).clamp(0.0, 1.0)
}

#[inline]
pub(crate) fn unit_to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
pub(crate) fn wrap01(v: f32) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    let mut w = v - v.floor();
    if !w.is_finite() {
        return 0.0;
    }
    if w < 0.0 {
        w += 1.0;
    }
    if w >= 1.0 { 0.0 } else { w }
}

/// Sine of a phase measured in whole turns. `turns` and `turns + integer` match.
#[inline]
pub(crate) fn sin_turns(turns: f32) -> f32 {
    if !turns.is_finite() {
        return 0.0;
    }
    let frac = turns - turns.floor();
    (frac * std::f32::consts::TAU).sin()
}
