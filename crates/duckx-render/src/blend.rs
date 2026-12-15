//! Clean-room pixel compositing and blend mode kernels for Duckx Canvas.
//!
//! Implemented directly from public specifications:
//! - W3C Compositing and Blending Level 1 (§10.1 separable & §10.2 non-separable blend modes)
//! - PDF / ISO 32000-2 blend definitions and standard Porter-Duff straight-alpha compositing
//! - Public-domain SplitMix64 spatial dithering (Steele, Lea & Flood, 2014) for Dissolve

use duckx_core::BlendMode;

/// Deterministic spatial threshold in `[0.0, 1.0)` for [`BlendMode::Dissolve`],
/// computed via SplitMix64 over pixel coordinates `(x, y)`.
#[inline]
pub(crate) fn dissolve_threshold(x: u32, y: u32) -> f32 {
    let mut z = ((u64::from(y) << 32) | u64::from(x)).wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    ((z >> 40) as f32) * (1.0 / 16_777_216.0)
}

/// Composites straight-alpha `top_px` over straight-alpha `base_px` at
/// `(x, y)` using `mode` and normalized `t_opacity` (`0.0..=1.0`).
#[inline]
pub(crate) fn blend_pixel(
    mode: BlendMode,
    x: u32,
    y: u32,
    base_px: [u8; 4],
    top_px: [u8; 4],
    t_opacity: f32,
) -> [u8; 4] {
    let ta = (top_px[3] as f32 / 255.0) * t_opacity.clamp(0.0, 1.0);
    if mode == BlendMode::Dissolve {
        if ta <= 0.0 {
            return base_px;
        }
        return if dissolve_threshold(x, y) < ta {
            [top_px[0], top_px[1], top_px[2], 255]
        } else {
            base_px
        };
    }

    if ta <= 1e-6 {
        return base_px;
    }
    let ba = base_px[3] as f32 / 255.0;
    let out_a = ta + ba * (1.0 - ta);
    if out_a <= 1e-6 {
        return [0, 0, 0, 0];
    }

    let cb = [
        base_px[0] as f32 / 255.0,
        base_px[1] as f32 / 255.0,
        base_px[2] as f32 / 255.0,
    ];
    let cs = [
        top_px[0] as f32 / 255.0,
        top_px[1] as f32 / 255.0,
        top_px[2] as f32 / 255.0,
    ];
    let blended = blend_rgb(mode, cb, cs);

    let mut out = [0u8; 4];
    for c in 0..3 {
        let co = ((1.0 - ta) * ba * cb[c] + (1.0 - ba) * ta * cs[c] + ta * ba * blended[c]) / out_a;
        out[c] = (co * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    out[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    out
}

/// Evaluates `B(Cb, Cs)` for all separable and non-separable blend modes.
#[inline]
pub(crate) fn blend_rgb(mode: BlendMode, cb: [f32; 3], cs: [f32; 3]) -> [f32; 3] {
    match mode {
        BlendMode::DarkerColor => {
            if luma(cs) + 1e-6 < luma(cb) {
                cs
            } else {
                cb
            }
        }
        BlendMode::LighterColor => {
            if luma(cs) > luma(cb) + 1e-6 {
                cs
            } else {
                cb
            }
        }
        BlendMode::Hue => apply_luma(apply_saturation(cs, chroma(cb)), luma(cb)),
        BlendMode::Saturation => apply_luma(apply_saturation(cb, chroma(cs)), luma(cb)),
        BlendMode::Color => apply_luma(cs, luma(cb)),
        BlendMode::Luminosity => apply_luma(cb, luma(cs)),
        m => [
            blend_channel(m, cb[0], cs[0]),
            blend_channel(m, cb[1], cs[1]),
            blend_channel(m, cb[2], cs[2]),
        ],
    }
}

/// Evaluates `B(cb, cs)` for separable blend modes in `[0.0, 1.0]`.
#[inline]
pub(crate) fn blend_channel(mode: BlendMode, cb: f32, cs: f32) -> f32 {
    match mode {
        BlendMode::Normal | BlendMode::Dissolve => cs,
        BlendMode::Darken => cb.min(cs),
        BlendMode::Multiply => cb * cs,
        BlendMode::ColorBurn => {
            if cb >= 1.0 {
                1.0
            } else if cs <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - cb) / cs).min(1.0)
            }
        }
        BlendMode::LinearBurn => (cb + cs - 1.0).max(0.0),
        BlendMode::Lighten => cb.max(cs),
        BlendMode::Screen => 1.0 - (1.0 - cb) * (1.0 - cs),
        BlendMode::ColorDodge => {
            if cb <= 0.0 {
                0.0
            } else if cs >= 1.0 {
                1.0
            } else {
                (cb / (1.0 - cs)).min(1.0)
            }
        }
        BlendMode::LinearDodge => (cb + cs).min(1.0),
        BlendMode::Overlay => {
            if cb <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        }
        BlendMode::SoftLight => {
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                let d = if cb <= 0.25 {
                    ((16.0 * cb - 12.0) * cb + 4.0) * cb
                } else {
                    cb.sqrt()
                };
                cb + (2.0 * cs - 1.0) * (d - cb)
            }
        }
        BlendMode::HardLight => {
            if cs <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        }
        BlendMode::VividLight => {
            if cs <= 0.5 {
                if cs <= 0.0 {
                    0.0
                } else {
                    (1.0 - (1.0 - cb) / (2.0 * cs)).clamp(0.0, 1.0)
                }
            } else if cs >= 1.0 {
                1.0
            } else {
                (cb / (2.0 * (1.0 - cs))).clamp(0.0, 1.0)
            }
        }
        BlendMode::LinearLight => (cb + 2.0 * cs - 1.0).clamp(0.0, 1.0),
        BlendMode::PinLight => {
            if cs <= 0.5 {
                cb.min(2.0 * cs)
            } else {
                cb.max(2.0 * cs - 1.0)
            }
        }
        BlendMode::HardMix => {
            if cb + cs >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        BlendMode::Difference => (cb - cs).abs(),
        BlendMode::Exclusion => cb + cs - 2.0 * cb * cs,
        BlendMode::Subtract => (cb - cs).max(0.0),
        BlendMode::Divide => {
            if cb <= 0.0 {
                0.0
            } else if cs <= 0.0 {
                1.0
            } else {
                (cb / cs).min(1.0)
            }
        }
        BlendMode::Reflect => {
            if cs >= 1.0 {
                1.0
            } else {
                (cb * cb / (1.0 - cs)).min(1.0)
            }
        }
        BlendMode::Glow => {
            if cb >= 1.0 {
                1.0
            } else {
                (cs * cs / (1.0 - cb)).min(1.0)
            }
        }
        BlendMode::Negation => (1.0 - (1.0 - cb - cs).abs()).clamp(0.0, 1.0),
        BlendMode::Xor => {
            let b = (cb.clamp(0.0, 1.0) * 255.0).round() as u8;
            let s = (cs.clamp(0.0, 1.0) * 255.0).round() as u8;
            f32::from(b ^ s) / 255.0
        }
        BlendMode::DarkerColor
        | BlendMode::LighterColor
        | BlendMode::Hue
        | BlendMode::Saturation
        | BlendMode::Color
        | BlendMode::Luminosity => cs,
    }
}

#[inline]
fn luma(rgb: [f32; 3]) -> f32 {
    0.30 * rgb[0] + 0.59 * rgb[1] + 0.11 * rgb[2]
}

#[inline]
fn chroma(rgb: [f32; 3]) -> f32 {
    rgb[0].max(rgb[1]).max(rgb[2]) - rgb[0].min(rgb[1]).min(rgb[2])
}

#[inline]
fn apply_saturation(rgb: [f32; 3], target_sat: f32) -> [f32; 3] {
    let (mut lo, mut mid, mut hi) = (0usize, 1usize, 2usize);
    if rgb[lo] > rgb[mid] {
        (lo, mid) = (mid, lo);
    }
    if rgb[mid] > rgb[hi] {
        (mid, hi) = (hi, mid);
    }
    if rgb[lo] > rgb[mid] {
        (lo, mid) = (mid, lo);
    }

    let mut out = [0.0f32; 3];
    let span = rgb[hi] - rgb[lo];
    if span > 0.0 {
        out[mid] = ((rgb[mid] - rgb[lo]) * target_sat) / span;
        out[hi] = target_sat;
    }
    out
}

#[inline]
fn clamp_gamut(rgb: [f32; 3]) -> [f32; 3] {
    let l = luma(rgb);
    let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
    let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
    let mut out = rgb;

    if min_c < 0.0 {
        let denom = l - min_c;
        for v in &mut out {
            *v = if l > 0.0 && denom > 0.0 {
                l + ((*v - l) * l) / denom
            } else {
                l
            };
        }
    }
    if max_c > 1.0 {
        let denom = max_c - l;
        for v in &mut out {
            *v = if l < 1.0 && denom > 0.0 {
                l + ((*v - l) * (1.0 - l)) / denom
            } else {
                l
            };
        }
    }
    out
}

#[inline]
fn apply_luma(rgb: [f32; 3], target_luma: f32) -> [f32; 3] {
    let delta = target_luma - luma(rgb);
    clamp_gamut([rgb[0] + delta, rgb[1] + delta, rgb[2] + delta])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-5
    }

    #[test]
    fn all_modes_stay_finite_and_in_unit_range() {
        let vals = [0.0, 0.25, 0.5, 0.75, 1.0];
        for mode in BlendMode::ALL {
            for &b in &vals {
                for &s in &vals {
                    let rgb = blend_rgb(mode, [b, b * 0.5, 1.0 - b], [s, 1.0 - s, s * 0.5]);
                    for c in rgb {
                        assert!(c.is_finite(), "{mode:?} produced non-finite {c}");
                        assert!(
                            (-1e-5..=1.0 + 1e-5).contains(&c),
                            "{mode:?} out of [0,1]: {c}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn separable_mode_reference_values() {
        assert!(approx(blend_channel(BlendMode::ColorBurn, 0.5, 0.5), 0.0));
        assert_eq!(blend_channel(BlendMode::ColorBurn, 1.0, 0.0), 1.0);
        assert_eq!(blend_channel(BlendMode::ColorBurn, 0.4, 0.0), 0.0);
        assert!(approx(
            blend_channel(BlendMode::LinearBurn, 0.75, 0.5),
            0.25
        ));
        assert!(approx(blend_channel(BlendMode::LinearBurn, 0.2, 0.2), 0.0));

        assert!(approx(blend_channel(BlendMode::ColorDodge, 0.25, 0.5), 0.5));
        assert_eq!(blend_channel(BlendMode::ColorDodge, 0.0, 1.0), 0.0);
        assert_eq!(blend_channel(BlendMode::ColorDodge, 0.4, 1.0), 1.0);
        assert!(approx(blend_channel(BlendMode::LinearDodge, 0.6, 0.3), 0.9));
        assert!(approx(blend_channel(BlendMode::LinearDodge, 0.8, 0.8), 1.0));

        assert!(approx(blend_channel(BlendMode::Overlay, 0.25, 0.5), 0.25));
        assert!(approx(blend_channel(BlendMode::Overlay, 0.75, 0.5), 0.75));

        // W3C Soft Light: cubic branch (cb <= 0.25) and sqrt branch (cb > 0.25)
        let dark_sl = blend_channel(BlendMode::SoftLight, 0.16, 0.75);
        let d_dark = ((16.0 * 0.16 - 12.0) * 0.16 + 4.0) * 0.16;
        assert!(approx(dark_sl, 0.16 + 0.5 * (d_dark - 0.16)));
        let bright_sl = blend_channel(BlendMode::SoftLight, 0.64, 0.75);
        assert!(approx(bright_sl, 0.64 + 0.5 * (0.8 - 0.64)));
        assert!(approx(blend_channel(BlendMode::SoftLight, 0.4, 0.5), 0.4));

        assert!(approx(blend_channel(BlendMode::HardLight, 0.5, 0.25), 0.25));
        assert!(approx(blend_channel(BlendMode::HardLight, 0.5, 0.75), 0.75));

        assert_eq!(blend_channel(BlendMode::VividLight, 0.0, 1.0), 1.0);
        assert_eq!(blend_channel(BlendMode::VividLight, 1.0, 0.0), 0.0);
        assert!(approx(blend_channel(BlendMode::VividLight, 0.5, 0.75), 1.0));
        assert!(approx(blend_channel(BlendMode::VividLight, 0.5, 0.25), 0.0));

        assert!(approx(
            blend_channel(BlendMode::LinearLight, 0.5, 0.75),
            1.0
        ));
        assert!(approx(
            blend_channel(BlendMode::LinearLight, 0.5, 0.25),
            0.0
        ));
        assert!(approx(blend_channel(BlendMode::PinLight, 0.8, 0.25), 0.5));
        assert!(approx(blend_channel(BlendMode::PinLight, 0.2, 0.75), 0.5));

        assert_eq!(blend_channel(BlendMode::HardMix, 1.0, 0.0), 1.0);
        assert_eq!(blend_channel(BlendMode::HardMix, 0.0, 1.0), 1.0);
        assert_eq!(blend_channel(BlendMode::HardMix, 0.6, 0.6), 1.0);
        assert_eq!(blend_channel(BlendMode::HardMix, 0.3, 0.3), 0.0);

        assert!(approx(blend_channel(BlendMode::Difference, 0.8, 0.3), 0.5));
        assert!(approx(blend_channel(BlendMode::Exclusion, 0.5, 0.5), 0.5));
        assert!(approx(blend_channel(BlendMode::Subtract, 0.7, 0.3), 0.4));
        assert!(approx(blend_channel(BlendMode::Subtract, 0.2, 0.5), 0.0));
        assert!(approx(blend_channel(BlendMode::Divide, 0.3, 0.6), 0.5));
        assert_eq!(blend_channel(BlendMode::Divide, 0.0, 0.0), 0.0);
        assert_eq!(blend_channel(BlendMode::Divide, 0.5, 0.0), 1.0);

        assert!(approx(blend_channel(BlendMode::Reflect, 0.5, 0.5), 0.5));
        assert_eq!(blend_channel(BlendMode::Reflect, 0.5, 1.0), 1.0);
        assert!(approx(blend_channel(BlendMode::Glow, 0.5, 0.5), 0.5));
        assert_eq!(blend_channel(BlendMode::Glow, 1.0, 0.5), 1.0);
        assert!(approx(blend_channel(BlendMode::Negation, 0.4, 0.3), 0.7));
        assert!(approx(blend_channel(BlendMode::Xor, 1.0, 1.0), 0.0));
        assert!(approx(blend_channel(BlendMode::Xor, 1.0, 0.0), 1.0));
    }

    #[test]
    fn non_separable_modes_preserve_luminance_and_break_ties() {
        let cb = [0.2, 0.5, 0.8];
        let cs = [0.9, 0.3, 0.1];

        for m in [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color] {
            let out = blend_rgb(m, cb, cs);
            assert!(
                (luma(out) - luma(cb)).abs() <= 1e-4,
                "{m:?} changed backdrop luma: {} vs {}",
                luma(out),
                luma(cb)
            );
        }
        let lum_out = blend_rgb(BlendMode::Luminosity, cb, cs);
        assert!((luma(lum_out) - luma(cs)).abs() <= 1e-4);

        let dark = [0.1, 0.2, 0.2];
        let bright = [0.8, 0.8, 0.7];
        assert_eq!(blend_rgb(BlendMode::DarkerColor, bright, dark), dark);
        assert_eq!(blend_rgb(BlendMode::LighterColor, dark, bright), bright);

        // Equal-luminance tie keeps backdrop
        let tie_b = [0.5, 0.5, 0.5];
        let tie_s = [0.4999999, 0.5, 0.5000001];
        assert_eq!(blend_rgb(BlendMode::DarkerColor, tie_b, tie_s), tie_b);
        assert_eq!(blend_rgb(BlendMode::LighterColor, tie_b, tie_s), tie_b);
    }

    #[test]
    fn dissolve_dithers_deterministically_and_binary() {
        let base = [20, 40, 60, 255];
        let top = [220, 180, 40, 255];

        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(blend_pixel(BlendMode::Dissolve, x, y, base, top, 0.0), base);
                assert_eq!(blend_pixel(BlendMode::Dissolve, x, y, base, top, 1.0), top);
            }
        }

        let mut picked_top = 0usize;
        let total = 32 * 32;
        for y in 0..32 {
            for x in 0..32 {
                let px = blend_pixel(BlendMode::Dissolve, x, y, base, top, 0.5);
                assert!(
                    px == base || px == top,
                    "dissolve produced intermediate pixel {px:?}"
                );
                if px == top {
                    picked_top += 1;
                }
            }
        }
        assert!(
            (400..=624).contains(&picked_top),
            "expected ~50% dissolve coverage, got {picked_top}/{total}"
        );
    }

    #[test]
    fn straight_alpha_compositing_handles_transparency_for_all_modes() {
        let opaque_base = [51, 102, 153, 255];
        let opaque_top = [204, 60, 120, 255];
        for mode in BlendMode::ALL {
            assert_eq!(
                blend_pixel(mode, 3, 4, opaque_base, [255, 0, 0, 0], 1.0),
                opaque_base
            );
            assert_eq!(
                blend_pixel(mode, 3, 4, [0, 0, 0, 0], opaque_top, 1.0),
                opaque_top
            );
        }

        // Alpha accumulation: 0.5 over 0.5 -> 0.75 (191/255)
        let r = blend_pixel(BlendMode::Screen, 0, 0, [0, 0, 0, 128], [0, 0, 0, 128], 1.0);
        assert!((i32::from(r[3]) - 191).abs() <= 1, "alpha={}", r[3]);
    }
}
