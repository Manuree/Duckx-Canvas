//! Stateless `u32` hashes. Wrapping mul, xor, and shift only, so a later WGSL port can match bit for bit.

#[inline]
pub(crate) fn mix(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    h
}

#[inline]
pub(crate) fn hash2(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = seed ^ 0x9e37_79b9;
    h = mix(h.wrapping_add(x as u32).wrapping_mul(0x85eb_ca6b));
    mix(h.wrapping_add(y as u32).wrapping_mul(0xc2b2_ae35))
}

#[inline]
pub(crate) fn hash3(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let h = hash2(x, y, seed);
    mix(h.wrapping_add(z as u32).wrapping_mul(0x27d4_eb2f))
}

/// 24-bit fraction in `[0, 1)`. The shift drops the low bits the mixer already folded.
#[inline]
pub(crate) fn hash_to_unit_f32(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// Box-Muller standard normal sample (`mean = 0`, `std_dev = 1`).
/// `u1` is shifted into `[2^-25, 1.0]` so `ln(u1)` and `sqrt(-2 ln u1)` are always finite.
#[inline]
pub(crate) fn hash_to_gaussian(h: u32) -> f32 {
    const HALF_INV_2_24: f32 = 1.0 / 33_554_432.0; // 2^-25 (0x33000000)
    let u1 = (hash_to_unit_f32(mix(h ^ 0x517c_c1b7)) + HALF_INV_2_24).min(1.0);
    let u2 = hash_to_unit_f32(mix(h ^ 0x9e37_79b9));
    (-2.0 * u1.ln()).sqrt() * (u2 * std::f32::consts::TAU).cos()
}

#[inline]
pub(crate) fn unit_channel(h: u32, salt: u32) -> f32 {
    hash_to_unit_f32(mix(h.wrapping_add(salt.wrapping_mul(0x9e37_79b9))))
}

#[inline]
pub(crate) fn cell_rgb(id: u32) -> [u8; 3] {
    let h = mix(id);
    [
        (h & 255) as u8,
        ((h >> 8) & 255) as u8,
        ((h >> 16) & 255) as u8,
    ]
}

const GRAD2: [[f32; 2]; 8] = [
    [1.0, 1.0],
    [-1.0, 1.0],
    [1.0, -1.0],
    [-1.0, -1.0],
    [1.0, 0.0],
    [-1.0, 0.0],
    [0.0, 1.0],
    [0.0, -1.0],
];

const GRAD3: [[f32; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

#[inline]
pub(crate) fn grad2(h: u32) -> [f32; 2] {
    GRAD2[(h & 7) as usize]
}

#[inline]
pub(crate) fn grad3(h: u32) -> [f32; 3] {
    GRAD3[(h % 12) as usize]
}
