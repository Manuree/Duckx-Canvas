//! Gradient noise on the integer lattice. Quintic blend, then mapped into `[0, 1]`.

use crate::fractal::Lattice;
use crate::hash::{grad2, grad3, hash2, hash3};
use crate::math::{fade_quintic, floor_i32, frac_part, lerp, to_unit_signed, wrap_index};

/// Peak of the raw 2D sum with the eight gradients below is under this.
const PERLIN2_BOUND: f32 = 0.72;
/// Peak of the raw 3D sum with the twelve edge gradients.
const PERLIN3_BOUND: f32 = 0.85;

pub(crate) fn sample(lat: Lattice, dim3: bool) -> f32 {
    if dim3 {
        perlin3(lat.x, lat.y, lat.z, lat.period, lat.seed)
    } else {
        perlin2(lat.x, lat.y, lat.period, lat.seed)
    }
}

fn perlin2(x: f32, y: f32, period: Option<u32>, seed: u32) -> f32 {
    let x0 = floor_i32(x);
    let y0 = floor_i32(y);
    let fx = frac_part(x, x0);
    let fy = frac_part(y, y0);
    let u = fade_quintic(fx);
    let v = fade_quintic(fy);
    let n00 = dot2(x0, y0, fx, fy, period, seed);
    let n10 = dot2(x0.wrapping_add(1), y0, fx - 1.0, fy, period, seed);
    let n01 = dot2(x0, y0.wrapping_add(1), fx, fy - 1.0, period, seed);
    let n11 = dot2(
        x0.wrapping_add(1),
        y0.wrapping_add(1),
        fx - 1.0,
        fy - 1.0,
        period,
        seed,
    );
    to_unit_signed(lerp(lerp(n00, n10, u), lerp(n01, n11, u), v), PERLIN2_BOUND)
}

fn perlin3(x: f32, y: f32, z: f32, period: Option<u32>, seed: u32) -> f32 {
    let x0 = floor_i32(x);
    let y0 = floor_i32(y);
    let z0 = floor_i32(z);
    let fx = frac_part(x, x0);
    let fy = frac_part(y, y0);
    let fz = frac_part(z, z0);
    let u = fade_quintic(fx);
    let v = fade_quintic(fy);
    let w = fade_quintic(fz);
    let dot = |dx: i32, dy: i32, dz: i32| -> f32 {
        dot3(
            [
                x0.wrapping_add(dx),
                y0.wrapping_add(dy),
                z0.wrapping_add(dz),
            ],
            [fx - dx as f32, fy - dy as f32, fz - dz as f32],
            period,
            seed,
        )
    };
    let x00 = lerp(dot(0, 0, 0), dot(1, 0, 0), u);
    let x10 = lerp(dot(0, 1, 0), dot(1, 1, 0), u);
    let x01 = lerp(dot(0, 0, 1), dot(1, 0, 1), u);
    let x11 = lerp(dot(0, 1, 1), dot(1, 1, 1), u);
    to_unit_signed(lerp(lerp(x00, x10, v), lerp(x01, x11, v), w), PERLIN3_BOUND)
}

fn dot2(ix: i32, iy: i32, dx: f32, dy: f32, period: Option<u32>, seed: u32) -> f32 {
    let g = grad2(hash2(wrap_index(ix, period), wrap_index(iy, period), seed));
    g[0] * dx + g[1] * dy
}

fn dot3(cell: [i32; 3], delta: [f32; 3], period: Option<u32>, seed: u32) -> f32 {
    let g = grad3(hash3(
        wrap_index(cell[0], period),
        wrap_index(cell[1], period),
        wrap_index(cell[2], period),
        seed,
    ));
    g[0] * delta[0] + g[1] * delta[1] + g[2] * delta[2]
}
