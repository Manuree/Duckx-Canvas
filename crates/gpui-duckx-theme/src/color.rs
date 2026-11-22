//! Framework-agnostic color type used by every token.
//!
//! Stored as straight (non-premultiplied) sRGB floats in `0..=1`.
//! Serialized as hex strings (`#rrggbb` or `#rrggbbaa`) to match the theme file format.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorParseError(pub String);

impl fmt::Display for ColorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid hex color `{}`", self.0)
    }
}

impl std::error::Error for ColorParseError {}

impl Color {
    pub const TRANSPARENT: Color = Color::rgba8(0, 0, 0, 0.0);
    pub const WHITE: Color = Color::rgb8(255, 255, 255);
    pub const BLACK: Color = Color::rgb8(0, 0, 0);

    pub const fn rgb8(r: u8, g: u8, b: u8) -> Self {
        Self::rgba8(r, g, b, 1.0)
    }

    pub const fn rgba8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    /// `0xRRGGBB`
    pub const fn hex(rgb: u32) -> Self {
        Self::rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    /// Parses `#rgb`, `#rrggbb` or `#rrggbbaa` (leading `#` optional).
    pub fn from_hex(input: &str) -> Result<Self, ColorParseError> {
        let err = || ColorParseError(input.to_string());
        let s = input.trim().trim_start_matches('#');
        if !s.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(err());
        }
        let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| err());
        match s.len() {
            3 => {
                let nib = |i: usize| {
                    u8::from_str_radix(&s[i..i + 1], 16)
                        .map(|v| v * 17)
                        .map_err(|_| err())
                };
                Ok(Self::rgb8(nib(0)?, nib(1)?, nib(2)?))
            }
            6 => Ok(Self::rgb8(byte(0)?, byte(2)?, byte(4)?)),
            8 => Ok(Self::rgba8(
                byte(0)?,
                byte(2)?,
                byte(4)?,
                byte(6)? as f32 / 255.0,
            )),
            _ => Err(err()),
        }
    }

    fn channel_u8(v: f32) -> u8 {
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    pub fn to_rgb8(self) -> [u8; 3] {
        [
            Self::channel_u8(self.r),
            Self::channel_u8(self.g),
            Self::channel_u8(self.b),
        ]
    }

    /// `#rrggbb`, or `#rrggbbaa` when not fully opaque.
    pub fn to_hex(self) -> String {
        let [r, g, b] = self.to_rgb8();
        if self.a >= 0.999 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{:02x}", Self::channel_u8(self.a))
        }
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self {
            a: a.clamp(0.0, 1.0),
            ..self
        }
    }

    /// Multiplies the current alpha (token derivation rule: `base × *_opacity`).
    pub fn opacity(self, factor: f32) -> Self {
        self.with_alpha(self.a * factor)
    }

    /// Linear interpolation in sRGB space.
    pub fn mix(self, other: Color, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let l = |a: f32, b: f32| a + (b - a) * t;
        Self {
            r: l(self.r, other.r),
            g: l(self.g, other.g),
            b: l(self.b, other.b),
            a: l(self.a, other.a),
        }
    }

    /// Source-over composite of `self` on top of an opaque-ish `bg`.
    pub fn over(self, bg: Color) -> Self {
        let a = self.a + bg.a * (1.0 - self.a);
        if a <= f32::EPSILON {
            return Color::TRANSPARENT;
        }
        let c = |f: f32, b: f32| (f * self.a + b * bg.a * (1.0 - self.a)) / a;
        Self {
            r: c(self.r, bg.r),
            g: c(self.g, bg.g),
            b: c(self.b, bg.b),
            a,
        }
    }

    /// WCAG relative luminance (alpha ignored).
    pub fn relative_luminance(self) -> f32 {
        fn lin(c: f32) -> f32 {
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// WCAG contrast ratio between two colors (`1.0..=21.0`).
    /// Translucent foregrounds are composited over `bg` first.
    pub fn contrast_ratio(fg: Color, bg: Color) -> f32 {
        let bg = bg.with_alpha(1.0);
        let fg = fg.over(bg);
        let (l1, l2) = (fg.relative_luminance(), bg.relative_luminance());
        let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// Hue `0..360`, saturation `0..1`, value `0..1`.
    pub fn to_hsv(self) -> (f32, f32, f32) {
        let max = self.r.max(self.g).max(self.b);
        let min = self.r.min(self.g).min(self.b);
        let d = max - min;
        let h = if d <= f32::EPSILON {
            0.0
        } else if max == self.r {
            60.0 * (((self.g - self.b) / d).rem_euclid(6.0))
        } else if max == self.g {
            60.0 * ((self.b - self.r) / d + 2.0)
        } else {
            60.0 * ((self.r - self.g) / d + 4.0)
        };
        let s = if max <= f32::EPSILON { 0.0 } else { d / max };
        (h, s, max)
    }

    pub fn from_hsv(h: f32, s: f32, v: f32, a: f32) -> Self {
        let h = h.rem_euclid(360.0);
        let s = s.clamp(0.0, 1.0);
        let v = v.clamp(0.0, 1.0);
        let c = v * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = v - c;
        let (r, g, b) = match (h / 60.0) as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        Self {
            r: r + m,
            g: g + m,
            b: b + m,
            a,
        }
    }

    /// Hue `0..360`, saturation `0..1`, lightness `0..1`.
    pub fn to_hsl(self) -> (f32, f32, f32) {
        let max = self.r.max(self.g).max(self.b);
        let min = self.r.min(self.g).min(self.b);
        let d = max - min;
        let l = (max + min) * 0.5;
        let h = if d <= f32::EPSILON {
            0.0
        } else if max == self.r {
            60.0 * (((self.g - self.b) / d).rem_euclid(6.0))
        } else if max == self.g {
            60.0 * ((self.b - self.r) / d + 2.0)
        } else {
            60.0 * ((self.r - self.g) / d + 4.0)
        };
        let s = if d <= f32::EPSILON {
            0.0
        } else {
            d / (1.0 - (2.0 * l - 1.0).abs()).max(f32::EPSILON)
        };
        (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
    }

    pub fn from_hsl(h: f32, s: f32, l: f32, a: f32) -> Self {
        let s = s.clamp(0.0, 1.0);
        let l = l.clamp(0.0, 1.0);
        let v = l + s * l.min(1.0 - l);
        let sv = if v <= f32::EPSILON {
            0.0
        } else {
            2.0 * (1.0 - l / v)
        };
        Self::from_hsv(h, sv, v, a)
    }

    /// OKLCH: lightness `0..1`, chroma `>= 0`, hue `0..360`.
    pub fn to_oklch(self) -> (f32, f32, f32) {
        fn lin(c: f32) -> f32 {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        let (r, g, b) = (lin(self.r), lin(self.g), lin(self.b));
        let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let ok_l = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
        let ok_a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let ok_b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        let c = (ok_a * ok_a + ok_b * ok_b).sqrt();
        let h = if c < 1e-5 {
            0.0
        } else {
            ok_b.atan2(ok_a).to_degrees().rem_euclid(360.0)
        };
        (ok_l.clamp(0.0, 1.0), c, h)
    }

    pub fn from_oklch(l: f32, c: f32, h: f32, a: f32) -> Self {
        fn enc(c: f32) -> f32 {
            let c = c.clamp(0.0, 1.0);
            if c <= 0.003_130_8 {
                12.92 * c
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
        }
        let l = l.clamp(0.0, 1.0);
        let c = c.max(0.0);
        let hr = h.to_radians();
        let (ok_a, ok_b) = (c * hr.cos(), c * hr.sin());
        let l_ = l + 0.396_337_78 * ok_a + 0.215_803_76 * ok_b;
        let m_ = l - 0.105_561_346 * ok_a - 0.063_854_17 * ok_b;
        let s_ = l - 0.089_484_18 * ok_a - 1.291_485_5 * ok_b;
        let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
        let r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
        let g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
        let b = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;
        Self {
            r: enc(r),
            g: enc(g),
            b: enc(b),
            a: a.clamp(0.0, 1.0),
        }
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Color::from_hex(&s).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        for s in ["#f7995e", "#000000", "#ffffff", "#30304280"] {
            assert_eq!(Color::from_hex(s).unwrap().to_hex(), s);
        }
        assert_eq!(Color::from_hex("#fff").unwrap(), Color::WHITE);
        assert!(Color::from_hex("#ggg").is_err());
        assert!(Color::from_hex("#12345").is_err());
    }

    #[test]
    fn contrast_black_white() {
        let r = Color::contrast_ratio(Color::BLACK, Color::WHITE);
        assert!((r - 21.0).abs() < 0.01);
    }

    #[test]
    fn hsv_round_trip() {
        let c = Color::hex(0xf7995e);
        let (h, s, v) = c.to_hsv();
        assert_eq!(Color::from_hsv(h, s, v, 1.0).to_hex(), c.to_hex());
    }

    #[test]
    fn hsl_round_trip() {
        for c in [
            Color::hex(0xf7995e),
            Color::hex(0x3b82f6),
            Color::WHITE,
            Color::BLACK,
            Color::hex(0x808080),
            Color::hex(0x56cfe1).with_alpha(0.4),
        ] {
            let (h, s, l) = c.to_hsl();
            let back = Color::from_hsl(h, s, l, c.a);
            assert_eq!(back.to_hex(), c.to_hex(), "{}", c.to_hex());
        }
    }

    #[test]
    fn oklch_round_trip() {
        for c in [
            Color::hex(0xf7995e),
            Color::hex(0x3b82f6),
            Color::WHITE,
            Color::BLACK,
            Color::hex(0x808080),
            Color::hex(0xc77dff).with_alpha(0.25),
        ] {
            let (l, ch, h) = c.to_oklch();
            let back = Color::from_oklch(l, ch, h, c.a);
            assert_eq!(back.to_hex(), c.to_hex(), "{}", c.to_hex());
        }
    }
}
