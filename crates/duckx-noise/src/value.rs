//! Value noise. Lattice hashes in `[0, 1)`, quintic interpolation.

use crate::fractal::Lattice;
use crate::hash::{hash_to_unit_f32, hash2, hash3};
use crate::math::{fade_quintic, floor_i32, frac_part, lerp, wrap_index};

pub(crate) fn sample(lat: Lattice, dim3: bool) -> f32 {
    if dim3 {
        value3(lat.x, lat.y, lat.z, lat.period, lat.seed)
    } else {
        value2(lat.x, lat.y, lat.period, lat.seed)
    }
}

fn value2(x: f32, y: f32, period: Option<u32>, seed: u32) -> f32 {
    let x0 = floor_i32(x);
    let y0 = floor_i32(y);
    let fx = frac_part(x, x0);
    let fy = frac_part(y, y0);
    let u = fade_quintic(fx);
    let v = fade_quintic(fy);
    let n00 = corner(x0, y0, period, seed);
    let n10 = corner(x0.wrapping_add(1), y0, period, seed);
    let n01 = corner(x0, y0.wrapping_add(1), period, seed);
    let n11 = corner(x0.wrapping_add(1), y0.wrapping_add(1), period, seed);
    lerp(lerp(n00, n10, u), lerp(n01, n11, u), v)
}

fn value3(x: f32, y: f32, z: f32, period: Option<u32>, seed: u32) -> f32 {
    let x0 = floor_i32(x);
    let y0 = floor_i32(y);
    let z0 = floor_i32(z);
    let fx = frac_part(x, x0);
    let fy = frac_part(y, y0);
    let fz = frac_part(z, z0);
    let u = fade_quintic(fx);
    let v = fade_quintic(fy);
    let w = fade_quintic(fz);
    let sample = |dx: i32, dy: i32, dz: i32| -> f32 {
        let ix = wrap_index(x0.wrapping_add(dx), period);
        let iy = wrap_index(y0.wrapping_add(dy), period);
        let iz = wrap_index(z0.wrapping_add(dz), period);
        hash_to_unit_f32(hash3(ix, iy, iz, seed))
    };
    let x00 = lerp(sample(0, 0, 0), sample(1, 0, 0), u);
    let x10 = lerp(sample(0, 1, 0), sample(1, 1, 0), u);
    let x01 = lerp(sample(0, 0, 1), sample(1, 0, 1), u);
    let x11 = lerp(sample(0, 1, 1), sample(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w)
}

fn corner(ix: i32, iy: i32, period: Option<u32>, seed: u32) -> f32 {
    let ix = wrap_index(ix, period);
    let iy = wrap_index(iy, period);
    hash_to_unit_f32(hash2(ix, iy, seed))
}
