// duckx-noise-shader common
// Shared hash, lattice helpers, and the 144-byte uniform block.
// Word layout matches `pack_params` in gpu.rs. Nine vec4s, no padding.

struct Params {
    size: vec4<u32>,
    flags: vec4<u32>,
    seed_pack: vec4<u32>,
    warp_pack: vec4<u32>,
    field: vec4<f32>,
    frac: vec4<f32>,
    post: vec4<f32>,
    ramp_a: vec4<f32>,
    ramp_b: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> warp_px: array<u32>;
@group(0) @binding(2) var<storage, read_write> out_px: array<u32>;

const MAX_PERIOD: u32 = 8388608u;
const F32_MAX_BITS: u32 = 0x7f7fffffu;
const TAU_BITS: u32 = 0x40c90fdbu;
const INV_2_24_BITS: u32 = 0x33800000u;
const HALF_INV_2_24_BITS: u32 = 0x33000000u;
const INV_6_BITS: u32 = 0x3e2aaaabu;
const INV_5_BITS: u32 = 0x3e4ccccdu;
const RGB_SEED_G: u32 = 0x9e3779b9u;
const RGB_SEED_B: u32 = 0x3c6ef372u;

fn is_finite_f(v: f32) -> bool {
    return (bitcast<u32>(v) & 0x7fffffffu) < 0x7f800000u;
}

fn iadd(a: i32, b: i32) -> i32 {
    return bitcast<i32>(bitcast<u32>(a) + bitcast<u32>(b));
}

fn isub(a: i32, b: i32) -> i32 {
    return bitcast<i32>(bitcast<u32>(a) - bitcast<u32>(b));
}

fn imul(a: i32, b: i32) -> i32 {
    return bitcast<i32>(bitcast<u32>(a) * bitcast<u32>(b));
}

fn round_away(v: f32) -> f32 {
    if (!is_finite_f(v)) {
        return 0.0;
    }
    if (v >= 0.0) {
        return floor(v + 0.5);
    }
    return ceil(v - 0.5);
}

fn f32_to_u32_sat(v: f32) -> u32 {
    if (!is_finite_f(v) || v <= 0.0) {
        return 0u;
    }
    if (v >= 4294967296.0) {
        return 0xffffffffu;
    }
    return u32(v);
}

fn floor_i32(v: f32) -> i32 {
    if (!is_finite_f(v)) {
        return 0;
    }
    let f = floor(v);
    if (f >= 2147483648.0) {
        return 2147483647;
    }
    if (f <= -2147483648.0) {
        return bitcast<i32>(0x80000000u);
    }
    return i32(f);
}

fn frac_part(v: f32, i: i32) -> f32 {
    let f = v - f32(i);
    if (f >= 0.0 && f < 1.0) {
        return f;
    }
    return 0.0;
}

fn fade_quintic(t: f32) -> f32 {
    let u = clamp(t, 0.0, 1.0);
    return u * u * u * (u * (u * 6.0 - 15.0) + 10.0);
}

fn fade_cubic(t: f32) -> f32 {
    let u = clamp(t, 0.0, 1.0);
    return u * u * (3.0 - 2.0 * u);
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    return a + (b - a) * t;
}

fn to_unit_signed(n: f32, bound: f32) -> f32 {
    if (!is_finite_f(n) || !is_finite_f(bound) || bound <= 0.0) {
        return 0.5;
    }
    return clamp((n / bound) * 0.5 + 0.5, 0.0, 1.0);
}

fn smin_poly(a: f32, b: f32, k: f32) -> f32 {
    if (!is_finite_f(k) || k <= 0.0) {
        return min(a, b);
    }
    let h = max((k - abs(a - b)) / k, 0.0);
    return min(a, b) - h * h * k * 0.25;
}

// Truncating `%`, then a non-negative adjustment. Matches `i32::rem_euclid`.
fn rem_euclid_i(v: i32, m: i32) -> i32 {
    let r = v % m;
    if (r < 0) {
        return r + m;
    }
    return r;
}

fn wrap_index(i: i32, period: u32, has_period: u32) -> i32 {
    if (has_period == 0u) {
        return i;
    }
    return rem_euclid_i(i, bitcast<i32>(period));
}

fn wrap01(v: f32) -> f32 {
    if (!is_finite_f(v)) {
        return 0.0;
    }
    var w = v - floor(v);
    if (!is_finite_f(w)) {
        return 0.0;
    }
    if (w < 0.0) {
        w = w + 1.0;
    }
    if (w >= 1.0) {
        return 0.0;
    }
    return w;
}

fn prep_coord(v: f32, tileable: bool) -> f32 {
    if (!is_finite_f(v)) {
        return 0.0;
    }
    if (tileable) {
        if ((v >= 0.0 && v <= 1.0) || abs(v) <= 8.0) {
            return v;
        }
        return wrap01(v);
    }
    return clamp(v, -1000000.0, 1000000.0);
}

fn sin_turns(turns: f32) -> f32 {
    if (!is_finite_f(turns)) {
        return 0.0;
    }
    let turns_frac = turns - floor(turns);
    return sin(turns_frac * bitcast<f32>(TAU_BITS));
}

fn mix_hash(h_in: u32) -> u32 {
    var h = h_in;
    h = h ^ (h >> 16u);
    h = h * 0x7feb352du;
    h = h ^ (h >> 15u);
    h = h * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return h;
}

fn hash2(x: i32, y: i32, seed: u32) -> u32 {
    var h = seed ^ 0x9e3779b9u;
    h = mix_hash((h + bitcast<u32>(x)) * 0x85ebca6bu);
    return mix_hash((h + bitcast<u32>(y)) * 0xc2b2ae35u);
}

fn hash3(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let h = hash2(x, y, seed);
    return mix_hash((h + bitcast<u32>(z)) * 0x27d4eb2fu);
}

fn hash_to_unit(h: u32) -> f32 {
    return f32(h >> 8u) * bitcast<f32>(INV_2_24_BITS);
}

fn hash_to_gaussian(h: u32) -> f32 {
    let u1 = min(hash_to_unit(mix_hash(h ^ 0x517cc1b7u)) + bitcast<f32>(HALF_INV_2_24_BITS), 1.0);
    let u2 = hash_to_unit(mix_hash(h ^ 0x9e3779b9u));
    return sqrt(-2.0 * log(u1)) * cos(u2 * bitcast<f32>(TAU_BITS));
}

fn unit_channel(h: u32, salt: u32) -> f32 {
    return hash_to_unit(mix_hash(h + salt * 0x9e3779b9u));
}

fn cell_rgb_of(id: u32) -> vec3<u32> {
    let h = mix_hash(id);
    return vec3<u32>(h & 255u, (h >> 8u) & 255u, (h >> 16u) & 255u);
}

fn unit_to_u8(v: f32) -> u32 {
    return u32(round_away(clamp(v, 0.0, 1.0) * 255.0));
}

struct Lattice {
    x: f32,
    y: f32,
    z: f32,
    period: u32,
    has_period: u32,
    seed: u32,
}

struct Field {
    value: f32,
    cell_id: u32,
    r: u32,
    g: u32,
    b: u32,
}

struct FractalIn {
    mode: u32,
    octaves: u32,
    seed: u32,
    scale: f32,
    lacunarity: f32,
    persistence: f32,
    tileable: u32,
}
