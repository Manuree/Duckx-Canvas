//! sRGB transfer-function lookup tables.
//!
//! Decoding an 8-bit value to a float and encoding a float back to 8 bits is
//! done through small tables. This keeps the hot loops free of `powf` calls
//! while remaining exact enough to round-trip every byte value.

use std::sync::OnceLock;

/// A pair of 8-bit <-> float transfer tables for one rendering mode.
pub(crate) struct Lut {
    /// sRGB code value (0..=255) to working float.
    pub(crate) to_lin: [f32; 256],
    /// Working float (0..=65535) to sRGB code value.
    pub(crate) to_u8: Vec<u8>,
}

impl Lut {
    fn build(linear: bool) -> Self {
        let mut to_lin = [0.0_f32; 256];
        let mut to_u8 = vec![0_u8; 65536];

        if linear {
            for (i, slot) in to_lin.iter_mut().enumerate() {
                *slot = srgb_eotf(i as f32 / 255.0);
            }
            for (j, slot) in to_u8.iter_mut().enumerate() {
                let v = 255.0 * srgb_oetf(j as f32 / 65535.0);
                *slot = v.round().clamp(0.0, 255.0) as u8;
            }
        } else {
            for (i, slot) in to_lin.iter_mut().enumerate() {
                *slot = i as f32 / 255.0;
            }
            for (j, slot) in to_u8.iter_mut().enumerate() {
                let v = 255.0 * j as f32 / 65535.0;
                *slot = v.round().clamp(0.0, 255.0) as u8;
            }
        }

        Self { to_lin, to_u8 }
    }

    /// Encodes a working float into an 8-bit sRGB code value.
    pub(crate) fn encode(&self, v: f32) -> u8 {
        let idx = (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as usize;
        self.to_u8[idx]
    }
}

/// Returns the shared lookup table for the requested colour space.
pub(crate) fn lut(linear: bool) -> &'static Lut {
    static LINEAR: OnceLock<Lut> = OnceLock::new();
    static DIRECT: OnceLock<Lut> = OnceLock::new();
    let cell = if linear { &LINEAR } else { &DIRECT };
    cell.get_or_init(|| Lut::build(linear))
}

/// sRGB electro-optical transfer function (encoded value to linear light).
fn srgb_eotf(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// sRGB opto-electronic transfer function (linear light to encoded value).
fn srgb_oetf(l: f32) -> f32 {
    if l <= 0.003_130_8 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::lut;

    #[test]
    fn byte_round_trip_is_exact_in_both_modes() {
        for linear in [true, false] {
            let table = lut(linear);
            for i in 0..=255_u8 {
                let encoded = table.encode(table.to_lin[i as usize]);
                assert_eq!(encoded, i, "mode linear={linear} value {i}");
            }
        }
    }

    #[test]
    fn clamps_out_of_range_input() {
        for linear in [true, false] {
            let table = lut(linear);
            assert_eq!(table.encode(-10.0), 0);
            assert_eq!(table.encode(10.0), 255);
        }
    }
}
