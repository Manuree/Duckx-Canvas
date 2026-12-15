//! Simplex gradient noise.
//!
//! A square period does not land on the 2D simplex lattice, because that skew is irrational.
//! 3D simplex skew is `1/3`, so a translation of `P` along an axis is an integer lattice
//! translation when `P` is a multiple of 3. Hash keys are the unskewed lattice point scaled
//! by 6, taken mod `6P`. 2D tileable noise is the `z = 0` slice of that periodic field.

use crate::fractal::Lattice;
use crate::hash::{grad2, grad3, hash2, hash3};
use crate::math::{floor_i32, to_unit_signed};

const F2: f32 = 0.366_025_42;
const G2: f32 = 0.211_324_87;
const F3: f32 = 1.0 / 3.0;
const G3: f32 = 1.0 / 6.0;
const SIMPLEX2_SCALE: f32 = 70.0;
const SIMPLEX3_SCALE: f32 = 32.0;

pub(crate) fn sample(lat: Lattice, dim3: bool) -> f32 {
    match (dim3, lat.period) {
        (false, None) => simplex2(lat.x, lat.y, lat.seed),
        (true, None) => simplex3(lat.x, lat.y, lat.z, lat.seed),
        (_, Some(period)) => {
            let period = align_simplex_period(period);
            let z = if dim3 { lat.z } else { 0.0 };
            simplex3_periodic(lat.x, lat.y, z, period, lat.seed)
        }
    }
}

/// Nearest multiple of 3 in `3..=255`. Used for the base tile period only.
pub(crate) fn snap_simplex_period(period: u32) -> u32 {
    let p = period.clamp(3, 255);
    let rem = p % 3;
    if rem == 0 {
        return p;
    }
    let down = p - rem;
    let up = down + 3;
    if up > 255 || p - down < up - p {
        down.max(3)
    } else {
        up
    }
}

/// Keep an octave period that is already a multiple of 3. Do not clamp it back to 255.
fn align_simplex_period(period: u32) -> u32 {
    let p = period.max(3);
    let rem = p % 3;
    if rem == 0 { p } else { p - rem }
}

fn simplex2(x: f32, y: f32, seed: u32) -> f32 {
    let s = (x + y) * F2;
    let i = floor_i32(x + s);
    let j = floor_i32(y + s);
    let t = (i as f32 + j as f32) * G2;
    let x0 = x - i as f32 + t;
    let y0 = y - j as f32 + t;
    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
    let x1 = x0 - i1 as f32 + G2;
    let y1 = y0 - j1 as f32 + G2;
    let x2 = x0 - 1.0 + 2.0 * G2;
    let y2 = y0 - 1.0 + 2.0 * G2;
    let n = contrib2(x0, y0, i, j, seed)
        + contrib2(x1, y1, i.wrapping_add(i1), j.wrapping_add(j1), seed)
        + contrib2(x2, y2, i.wrapping_add(1), j.wrapping_add(1), seed);
    to_unit_signed(n * SIMPLEX2_SCALE, 1.0)
}

fn contrib2(dx: f32, dy: f32, i: i32, j: i32, seed: u32) -> f32 {
    let g = grad2(hash2(i, j, seed));
    let t = (0.5 - dx * dx - dy * dy).max(0.0);
    let t2 = t * t;
    t2 * t2 * (g[0] * dx + g[1] * dy)
}

fn simplex3(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    simplex3_hashed(x, y, z, |i, j, k| hash3(i, j, k, seed))
}

fn simplex3_periodic(x: f32, y: f32, z: f32, period: u32, seed: u32) -> f32 {
    simplex3_hashed(x, y, z, |i, j, k| hash_periodic(i, j, k, period, seed))
}

fn simplex3_hashed(x: f32, y: f32, z: f32, hash_corner: impl Fn(i32, i32, i32) -> u32) -> f32 {
    let s = (x + y + z) * F3;
    let i = floor_i32(x + s);
    let j = floor_i32(y + s);
    let k = floor_i32(z + s);
    let t = (i as f32 + j as f32 + k as f32) * G3;
    let x0 = x - i as f32 + t;
    let y0 = y - j as f32 + t;
    let z0 = z - k as f32 + t;
    let (i1, j1, k1, i2, j2, k2) = simplex_order(x0, y0, z0);
    let x1 = x0 - i1 as f32 + G3;
    let y1 = y0 - j1 as f32 + G3;
    let z1 = z0 - k1 as f32 + G3;
    let x2 = x0 - i2 as f32 + 2.0 * G3;
    let y2 = y0 - j2 as f32 + 2.0 * G3;
    let z2 = z0 - k2 as f32 + 2.0 * G3;
    let x3 = x0 - 1.0 + 3.0 * G3;
    let y3 = y0 - 1.0 + 3.0 * G3;
    let z3 = z0 - 1.0 + 3.0 * G3;
    let n = contrib3(x0, y0, z0, hash_corner(i, j, k))
        + contrib3(
            x1,
            y1,
            z1,
            hash_corner(i.wrapping_add(i1), j.wrapping_add(j1), k.wrapping_add(k1)),
        )
        + contrib3(
            x2,
            y2,
            z2,
            hash_corner(i.wrapping_add(i2), j.wrapping_add(j2), k.wrapping_add(k2)),
        )
        + contrib3(
            x3,
            y3,
            z3,
            hash_corner(i.wrapping_add(1), j.wrapping_add(1), k.wrapping_add(1)),
        );
    to_unit_signed(n * SIMPLEX3_SCALE, 1.0)
}

fn simplex_order(x0: f32, y0: f32, z0: f32) -> (i32, i32, i32, i32, i32, i32) {
    if x0 >= y0 {
        if y0 >= z0 {
            (1, 0, 0, 1, 1, 0)
        } else if x0 >= z0 {
            (1, 0, 0, 1, 0, 1)
        } else {
            (0, 0, 1, 1, 0, 1)
        }
    } else if y0 < z0 {
        (0, 0, 1, 0, 1, 1)
    } else if x0 < z0 {
        (0, 1, 0, 0, 1, 1)
    } else {
        (0, 1, 0, 1, 1, 0)
    }
}

fn contrib3(dx: f32, dy: f32, dz: f32, h: u32) -> f32 {
    let g = grad3(h);
    let t = (0.6 - dx * dx - dy * dy - dz * dz).max(0.0);
    let t2 = t * t;
    t2 * t2 * (g[0] * dx + g[1] * dy + g[2] * dz)
}

/// `6L - sum(L)` mod `6P`. A step of `P = 3M` along one axis moves this key by a multiple of `6P`.
fn hash_periodic(i: i32, j: i32, k: i32, period: u32, seed: u32) -> u32 {
    let modulus = (period as i32).saturating_mul(6);
    if modulus <= 0 {
        return hash3(i, j, k, seed);
    }
    let sum = i.wrapping_add(j).wrapping_add(k);
    let u = i.wrapping_mul(6).wrapping_sub(sum).rem_euclid(modulus);
    let v = j.wrapping_mul(6).wrapping_sub(sum).rem_euclid(modulus);
    let w = k.wrapping_mul(6).wrapping_sub(sum).rem_euclid(modulus);
    hash3(u, v, w, seed)
}
