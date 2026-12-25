// duckx-noise-shader basis
// Value, Perlin, simplex, Worley, and the shared octave loop.

fn grad2(h: u32) -> vec2<f32> {
    switch (h & 7u) {
        case 0u: { return vec2<f32>(1.0, 1.0); }
        case 1u: { return vec2<f32>(-1.0, 1.0); }
        case 2u: { return vec2<f32>(1.0, -1.0); }
        case 3u: { return vec2<f32>(-1.0, -1.0); }
        case 4u: { return vec2<f32>(1.0, 0.0); }
        case 5u: { return vec2<f32>(-1.0, 0.0); }
        case 6u: { return vec2<f32>(0.0, 1.0); }
        default: { return vec2<f32>(0.0, -1.0); }
    }
}

fn grad3(h: u32) -> vec3<f32> {
    switch (h % 12u) {
        case 0u: { return vec3<f32>(1.0, 1.0, 0.0); }
        case 1u: { return vec3<f32>(-1.0, 1.0, 0.0); }
        case 2u: { return vec3<f32>(1.0, -1.0, 0.0); }
        case 3u: { return vec3<f32>(-1.0, -1.0, 0.0); }
        case 4u: { return vec3<f32>(1.0, 0.0, 1.0); }
        case 5u: { return vec3<f32>(-1.0, 0.0, 1.0); }
        case 6u: { return vec3<f32>(1.0, 0.0, -1.0); }
        case 7u: { return vec3<f32>(-1.0, 0.0, -1.0); }
        case 8u: { return vec3<f32>(0.0, 1.0, 1.0); }
        case 9u: { return vec3<f32>(0.0, -1.0, 1.0); }
        case 10u: { return vec3<f32>(0.0, 1.0, -1.0); }
        default: { return vec3<f32>(0.0, -1.0, -1.0); }
    }
}

fn corner2(ix: i32, iy: i32, period: u32, has_period: u32, seed: u32) -> f32 {
    return hash_to_unit(hash2(wrap_index(ix, period, has_period), wrap_index(iy, period, has_period), seed));
}

fn value2(x: f32, y: f32, period: u32, has_period: u32, seed: u32) -> f32 {
    let x0 = floor_i32(x);
    let y0 = floor_i32(y);
    let fx = frac_part(x, x0);
    let fy = frac_part(y, y0);
    let u = fade_quintic(fx);
    let v = fade_quintic(fy);
    let n00 = corner2(x0, y0, period, has_period, seed);
    let n10 = corner2(iadd(x0, 1), y0, period, has_period, seed);
    let n01 = corner2(x0, iadd(y0, 1), period, has_period, seed);
    let n11 = corner2(iadd(x0, 1), iadd(y0, 1), period, has_period, seed);
    return lerp(lerp(n00, n10, u), lerp(n01, n11, u), v);
}

fn value_corner3(ix: i32, iy: i32, iz: i32, period: u32, has_period: u32, seed: u32) -> f32 {
    return hash_to_unit(hash3(
        wrap_index(ix, period, has_period),
        wrap_index(iy, period, has_period),
        wrap_index(iz, period, has_period),
        seed,
    ));
}

fn value3(x: f32, y: f32, z: f32, period: u32, has_period: u32, seed: u32) -> f32 {
    let x0 = floor_i32(x);
    let y0 = floor_i32(y);
    let z0 = floor_i32(z);
    let fx = frac_part(x, x0);
    let fy = frac_part(y, y0);
    let fz = frac_part(z, z0);
    let u = fade_quintic(fx);
    let v = fade_quintic(fy);
    let w = fade_quintic(fz);
    let x00 = lerp(
        value_corner3(x0, y0, z0, period, has_period, seed),
        value_corner3(iadd(x0, 1), y0, z0, period, has_period, seed),
        u,
    );
    let x10 = lerp(
        value_corner3(x0, iadd(y0, 1), z0, period, has_period, seed),
        value_corner3(iadd(x0, 1), iadd(y0, 1), z0, period, has_period, seed),
        u,
    );
    let x01 = lerp(
        value_corner3(x0, y0, iadd(z0, 1), period, has_period, seed),
        value_corner3(iadd(x0, 1), y0, iadd(z0, 1), period, has_period, seed),
        u,
    );
    let x11 = lerp(
        value_corner3(x0, iadd(y0, 1), iadd(z0, 1), period, has_period, seed),
        value_corner3(iadd(x0, 1), iadd(y0, 1), iadd(z0, 1), period, has_period, seed),
        u,
    );
    return lerp(lerp(x00, x10, v), lerp(x01, x11, v), w);
}

fn value_sample(lat: Lattice, dim3: bool) -> f32 {
    if (dim3) {
        return value3(lat.x, lat.y, lat.z, lat.period, lat.has_period, lat.seed);
    }
    return value2(lat.x, lat.y, lat.period, lat.has_period, lat.seed);
}

fn dot2(ix: i32, iy: i32, dx: f32, dy: f32, period: u32, has_period: u32, seed: u32) -> f32 {
    let g = grad2(hash2(wrap_index(ix, period, has_period), wrap_index(iy, period, has_period), seed));
    return g.x * dx + g.y * dy;
}

fn perlin2(x: f32, y: f32, period: u32, has_period: u32, seed: u32) -> f32 {
    let x0 = floor_i32(x);
    let y0 = floor_i32(y);
    let fx = frac_part(x, x0);
    let fy = frac_part(y, y0);
    let u = fade_quintic(fx);
    let v = fade_quintic(fy);
    let n00 = dot2(x0, y0, fx, fy, period, has_period, seed);
    let n10 = dot2(iadd(x0, 1), y0, fx - 1.0, fy, period, has_period, seed);
    let n01 = dot2(x0, iadd(y0, 1), fx, fy - 1.0, period, has_period, seed);
    let n11 = dot2(iadd(x0, 1), iadd(y0, 1), fx - 1.0, fy - 1.0, period, has_period, seed);
    return to_unit_signed(lerp(lerp(n00, n10, u), lerp(n01, n11, u), v), bitcast<f32>(0x3f3851ecu));
}

fn dot3(ix: i32, iy: i32, iz: i32, dx: f32, dy: f32, dz: f32, period: u32, has_period: u32, seed: u32) -> f32 {
    let g = grad3(hash3(
        wrap_index(ix, period, has_period),
        wrap_index(iy, period, has_period),
        wrap_index(iz, period, has_period),
        seed,
    ));
    return g.x * dx + g.y * dy + g.z * dz;
}

fn perlin3(x: f32, y: f32, z: f32, period: u32, has_period: u32, seed: u32) -> f32 {
    let x0 = floor_i32(x);
    let y0 = floor_i32(y);
    let z0 = floor_i32(z);
    let fx = frac_part(x, x0);
    let fy = frac_part(y, y0);
    let fz = frac_part(z, z0);
    let u = fade_quintic(fx);
    let v = fade_quintic(fy);
    let w = fade_quintic(fz);
    let x00 = lerp(
        dot3(x0, y0, z0, fx, fy, fz, period, has_period, seed),
        dot3(iadd(x0, 1), y0, z0, fx - 1.0, fy, fz, period, has_period, seed),
        u,
    );
    let x10 = lerp(
        dot3(x0, iadd(y0, 1), z0, fx, fy - 1.0, fz, period, has_period, seed),
        dot3(iadd(x0, 1), iadd(y0, 1), z0, fx - 1.0, fy - 1.0, fz, period, has_period, seed),
        u,
    );
    let x01 = lerp(
        dot3(x0, y0, iadd(z0, 1), fx, fy, fz - 1.0, period, has_period, seed),
        dot3(iadd(x0, 1), y0, iadd(z0, 1), fx - 1.0, fy, fz - 1.0, period, has_period, seed),
        u,
    );
    let x11 = lerp(
        dot3(x0, iadd(y0, 1), iadd(z0, 1), fx, fy - 1.0, fz - 1.0, period, has_period, seed),
        dot3(iadd(x0, 1), iadd(y0, 1), iadd(z0, 1), fx - 1.0, fy - 1.0, fz - 1.0, period, has_period, seed),
        u,
    );
    return to_unit_signed(lerp(lerp(x00, x10, v), lerp(x01, x11, v), w), bitcast<f32>(0x3f59999au));
}

fn perlin_sample(lat: Lattice, dim3: bool) -> f32 {
    if (dim3) {
        return perlin3(lat.x, lat.y, lat.z, lat.period, lat.has_period, lat.seed);
    }
    return perlin2(lat.x, lat.y, lat.period, lat.has_period, lat.seed);
}

fn contrib2(dx: f32, dy: f32, i: i32, j: i32, seed: u32) -> f32 {
    let g = grad2(hash2(i, j, seed));
    let t = max(0.5 - dx * dx - dy * dy, 0.0);
    let t2 = t * t;
    return t2 * t2 * (g.x * dx + g.y * dy);
}

fn simplex2(x: f32, y: f32, seed: u32) -> f32 {
    let f2 = bitcast<f32>(0x3ebb67afu);
    let g2 = bitcast<f32>(0x3e58658cu);
    let s = (x + y) * f2;
    let i = floor_i32(x + s);
    let j = floor_i32(y + s);
    let t = (f32(i) + f32(j)) * g2;
    let x0 = x - f32(i) + t;
    let y0 = y - f32(j) + t;
    var i1 = 0;
    var j1 = 1;
    if (x0 > y0) {
        i1 = 1;
        j1 = 0;
    }
    let x1 = x0 - f32(i1) + g2;
    let y1 = y0 - f32(j1) + g2;
    let x2 = x0 - 1.0 + 2.0 * g2;
    let y2 = y0 - 1.0 + 2.0 * g2;
    let n = contrib2(x0, y0, i, j, seed)
        + contrib2(x1, y1, iadd(i, i1), iadd(j, j1), seed)
        + contrib2(x2, y2, iadd(i, 1), iadd(j, 1), seed);
    return to_unit_signed(n * 70.0, 1.0);
}

struct SimplexOrder {
    i1: i32,
    j1: i32,
    k1: i32,
    i2: i32,
    j2: i32,
    k2: i32,
}

fn simplex_order(x0: f32, y0: f32, z0: f32) -> SimplexOrder {
    if (x0 >= y0) {
        if (y0 >= z0) {
            return SimplexOrder(1, 0, 0, 1, 1, 0);
        }
        if (x0 >= z0) {
            return SimplexOrder(1, 0, 0, 1, 0, 1);
        }
        return SimplexOrder(0, 0, 1, 1, 0, 1);
    }
    if (y0 < z0) {
        return SimplexOrder(0, 0, 1, 0, 1, 1);
    }
    if (x0 < z0) {
        return SimplexOrder(0, 1, 0, 0, 1, 1);
    }
    return SimplexOrder(0, 1, 0, 1, 1, 0);
}

fn contrib3(dx: f32, dy: f32, dz: f32, h: u32) -> f32 {
    let g = grad3(h);
    let t = max(bitcast<f32>(0x3f19999au) - dx * dx - dy * dy - dz * dz, 0.0);
    let t2 = t * t;
    return t2 * t2 * (g.x * dx + g.y * dy + g.z * dz);
}

fn saturating_mul_pos(a: i32, b: i32) -> i32 {
    if (a <= 0 || b <= 0) {
        return 0;
    }
    if (a > (2147483647 / b)) {
        return 2147483647;
    }
    return a * b;
}

// `6L - sum(L)` mod `6P`. A step of `P = 3M` moves the key by a multiple of `6P`.
fn hash_periodic(i: i32, j: i32, k: i32, period: u32, seed: u32) -> u32 {
    let modulus = saturating_mul_pos(bitcast<i32>(period), 6);
    if (modulus <= 0) {
        return hash3(i, j, k, seed);
    }
    let sum = iadd(iadd(i, j), k);
    let u = rem_euclid_i(isub(imul(i, 6), sum), modulus);
    let v = rem_euclid_i(isub(imul(j, 6), sum), modulus);
    let w = rem_euclid_i(isub(imul(k, 6), sum), modulus);
    return hash3(u, v, w, seed);
}

fn simplex_corner(i: i32, j: i32, k: i32, seed: u32, periodic: bool, period: u32) -> u32 {
    if (periodic) {
        return hash_periodic(i, j, k, period, seed);
    }
    return hash3(i, j, k, seed);
}

fn simplex3_hashed(x: f32, y: f32, z: f32, seed: u32, periodic: bool, period: u32) -> f32 {
    let f3 = bitcast<f32>(0x3eaaaaabu);
    let g3 = bitcast<f32>(0x3e2aaaabu);
    let s = (x + y + z) * f3;
    let i = floor_i32(x + s);
    let j = floor_i32(y + s);
    let k = floor_i32(z + s);
    let t = (f32(i) + f32(j) + f32(k)) * g3;
    let x0 = x - f32(i) + t;
    let y0 = y - f32(j) + t;
    let z0 = z - f32(k) + t;
    let ord = simplex_order(x0, y0, z0);
    let x1 = x0 - f32(ord.i1) + g3;
    let y1 = y0 - f32(ord.j1) + g3;
    let z1 = z0 - f32(ord.k1) + g3;
    let x2 = x0 - f32(ord.i2) + 2.0 * g3;
    let y2 = y0 - f32(ord.j2) + 2.0 * g3;
    let z2 = z0 - f32(ord.k2) + 2.0 * g3;
    let x3 = x0 - 1.0 + 3.0 * g3;
    let y3 = y0 - 1.0 + 3.0 * g3;
    let z3 = z0 - 1.0 + 3.0 * g3;
    let n = contrib3(x0, y0, z0, simplex_corner(i, j, k, seed, periodic, period))
        + contrib3(x1, y1, z1, simplex_corner(iadd(i, ord.i1), iadd(j, ord.j1), iadd(k, ord.k1), seed, periodic, period))
        + contrib3(x2, y2, z2, simplex_corner(iadd(i, ord.i2), iadd(j, ord.j2), iadd(k, ord.k2), seed, periodic, period))
        + contrib3(x3, y3, z3, simplex_corner(iadd(i, 1), iadd(j, 1), iadd(k, 1), seed, periodic, period));
    return to_unit_signed(n * 32.0, 1.0);
}

fn align_simplex_period(period: u32) -> u32 {
    let p = max(period, 3u);
    let rem = p % 3u;
    if (rem == 0u) {
        return p;
    }
    return p - rem;
}

fn simplex_sample(lat: Lattice, dim3: bool) -> f32 {
    if (lat.has_period == 0u) {
        if (dim3) {
            return simplex3_hashed(lat.x, lat.y, lat.z, lat.seed, false, 0u);
        }
        return simplex2(lat.x, lat.y, lat.seed);
    }
    let period = align_simplex_period(lat.period);
    var z = 0.0;
    if (dim3) {
        z = lat.z;
    }
    return simplex3_hashed(lat.x, lat.y, z, lat.seed, true, period);
}

fn dist2(x: f32, y: f32, metric: u32) -> f32 {
    if (metric == 1u) {
        return abs(x) + abs(y);
    }
    if (metric == 2u) {
        return max(abs(x), abs(y));
    }
    return sqrt(x * x + y * y);
}

fn dist3(x: f32, y: f32, z: f32, metric: u32) -> f32 {
    if (metric == 1u) {
        return abs(x) + abs(y) + abs(z);
    }
    if (metric == 2u) {
        return max(abs(x), max(abs(y), abs(z)));
    }
    return sqrt(x * x + y * y + z * z);
}

fn norm_dist(d: f32, metric: u32, dim3: bool) -> f32 {
    var limit = 0.5;
    if (metric == 0u) {
        if (dim3) {
            limit = bitcast<f32>(0x3f5db3d7u);
        } else {
            limit = bitcast<f32>(0x3f3504f3u);
        }
    } else if (metric == 1u) {
        if (dim3) {
            limit = 1.5;
        } else {
            limit = 1.0;
        }
    }
    return clamp(d / limit, 0.0, 1.0);
}

fn finish_worley(f1: f32, f2: f32, blended: f32, id: u32, dim3: bool) -> Field {
    let feature = params.seed_pack.w;
    let metric = params.seed_pack.z;
    var value = 0.0;
    if (feature == 1u) {
        value = norm_dist(f2, metric, dim3);
    } else if (feature == 2u) {
        value = norm_dist(max(f2 - f1, 0.0), metric, dim3);
    } else if (feature == 3u) {
        value = norm_dist(max(blended, 0.0), metric, dim3);
    } else if (feature == 4u) {
        value = hash_to_unit(id);
    } else {
        value = norm_dist(f1, metric, dim3);
    }
    let rgb = cell_rgb_of(id);
    return Field(value, id, rgb.x, rgb.y, rgb.z);
}

fn worley_sample(lat: Lattice, dim3: bool) -> Field {
    let xi = floor_i32(lat.x);
    let yi = floor_i32(lat.y);
    let zi = floor_i32(lat.z);
    let fx = frac_part(lat.x, xi);
    let fy = frac_part(lat.y, yi);
    let fz = frac_part(lat.z, zi);
    let metric = params.seed_pack.z;
    let jitter = params.frac.z;
    var f1 = bitcast<f32>(F32_MAX_BITS);
    var f2 = bitcast<f32>(F32_MAX_BITS);
    var blended = 0.0;
    var best_id = 0u;
    var started = false;
    var dz0 = 0;
    var dz1 = 0;
    if (dim3) {
        dz0 = -1;
        dz1 = 1;
    }
    for (var dz = dz0; dz <= dz1; dz = dz + 1) {
        for (var dy = -1; dy <= 1; dy = dy + 1) {
            for (var dx = -1; dx <= 1; dx = dx + 1) {
                let ix = wrap_index(iadd(xi, dx), lat.period, lat.has_period);
                let iy = wrap_index(iadd(yi, dy), lat.period, lat.has_period);
                var d = 0.0;
                var id = 0u;
                if (dim3) {
                    let iz = wrap_index(iadd(zi, dz), lat.period, lat.has_period);
                    id = hash3(ix, iy, iz, lat.seed);
                    let jx = (unit_channel(id, 1u) - 0.5) * jitter;
                    let jy = (unit_channel(id, 2u) - 0.5) * jitter;
                    let jz = (unit_channel(id, 3u) - 0.5) * jitter;
                    d = dist3(f32(dx) + 0.5 + jx - fx, f32(dy) + 0.5 + jy - fy, f32(dz) + 0.5 + jz - fz, metric);
                } else {
                    id = hash2(ix, iy, lat.seed);
                    let jx = (unit_channel(id, 1u) - 0.5) * jitter;
                    let jy = (unit_channel(id, 2u) - 0.5) * jitter;
                    d = dist2(f32(dx) + 0.5 + jx - fx, f32(dy) + 0.5 + jy - fy, metric);
                }
                if (!is_finite_f(d)) {
                    d = 0.0;
                }
                d = max(d, 0.0);
                if (!started) {
                    blended = d;
                    started = true;
                } else {
                    blended = smin_poly(blended, d, bitcast<f32>(0x3e4ccccdu));
                }
                if (d < f1 || (d == f1 && id < best_id)) {
                    f2 = f1;
                    f1 = d;
                    best_id = id;
                } else if (d < f2) {
                    f2 = d;
                }
            }
        }
    }
    return finish_worley(f1, f2, blended, best_id, dim3);
}

fn period_from_scale(scale: f32) -> u32 {
    let p = f32_to_u32_sat(round_away(scale));
    if (p == 0u) {
        return 1u;
    }
    return p;
}

fn next_period(period: u32, lac_in: u32) -> u32 {
    let lac = max(lac_in, 2u);
    if (lac != 0u && period > (MAX_PERIOD / lac)) {
        return max(period, 1u);
    }
    let prod = period * lac;
    if (prod >= 1u && prod <= MAX_PERIOD) {
        return prod;
    }
    return max(period, 1u);
}

fn lac_int(lac: f32) -> u32 {
    return f32_to_u32_sat(max(round_away(lac), 2.0));
}

fn shape_fractal(mode: u32, n_in: f32) -> f32 {
    var n = 0.0;
    if (is_finite_f(n_in)) {
        n = clamp(n_in, 0.0, 1.0);
    }
    if (mode == 2u) {
        return 1.0 - abs(n * 2.0 - 1.0);
    }
    if (mode == 3u) {
        return abs(n * 2.0 - 1.0);
    }
    if (mode == 4u) {
        let s = abs(n * 2.0 - 1.0);
        return s * s;
    }
    return n;
}

fn white_cell_hash(lat: Lattice, dim3: bool) -> u32 {
    let ix = wrap_index(floor_i32(lat.x), lat.period, lat.has_period);
    let iy = wrap_index(floor_i32(lat.y), lat.period, lat.has_period);
    if (dim3) {
        let iz = wrap_index(floor_i32(lat.z), lat.period, lat.has_period);
        return hash3(ix, iy, iz, lat.seed);
    }
    return hash2(ix, iy, lat.seed);
}

fn white_sample(lat: Lattice, dim3: bool) -> f32 {
    return hash_to_unit(white_cell_hash(lat, dim3));
}

fn gaussian_sample(lat: Lattice, dim3: bool) -> f32 {
    return clamp(0.5 + hash_to_gaussian(white_cell_hash(lat, dim3)) * bitcast<f32>(INV_6_BITS), 0.0, 1.0);
}

fn grain_axis(s: f32) -> f32 {
    return (1.0 - s) * (1.0 - s) + s * s;
}

fn corner_gaussian2(ix: i32, iy: i32, period: u32, has_period: u32, seed: u32) -> f32 {
    return hash_to_gaussian(hash2(wrap_index(ix, period, has_period), wrap_index(iy, period, has_period), seed));
}

fn corner_gaussian3(ix: i32, iy: i32, iz: i32, period: u32, has_period: u32, seed: u32) -> f32 {
    return hash_to_gaussian(hash3(
        wrap_index(ix, period, has_period),
        wrap_index(iy, period, has_period),
        wrap_index(iz, period, has_period),
        seed,
    ));
}

fn grain_lattice_sample(lat: Lattice, dim3: bool) -> f32 {
    let x0 = floor_i32(lat.x);
    let y0 = floor_i32(lat.y);
    let sx = fade_cubic(frac_part(lat.x, x0));
    let sy = fade_cubic(frac_part(lat.y, y0));
    if (dim3) {
        let z0 = floor_i32(lat.z);
        let sz = fade_cubic(frac_part(lat.z, z0));
        let x00 = lerp(
            corner_gaussian3(x0, y0, z0, lat.period, lat.has_period, lat.seed),
            corner_gaussian3(iadd(x0, 1), y0, z0, lat.period, lat.has_period, lat.seed),
            sx,
        );
        let x10 = lerp(
            corner_gaussian3(x0, iadd(y0, 1), z0, lat.period, lat.has_period, lat.seed),
            corner_gaussian3(iadd(x0, 1), iadd(y0, 1), z0, lat.period, lat.has_period, lat.seed),
            sx,
        );
        let x01 = lerp(
            corner_gaussian3(x0, y0, iadd(z0, 1), lat.period, lat.has_period, lat.seed),
            corner_gaussian3(iadd(x0, 1), y0, iadd(z0, 1), lat.period, lat.has_period, lat.seed),
            sx,
        );
        let x11 = lerp(
            corner_gaussian3(x0, iadd(y0, 1), iadd(z0, 1), lat.period, lat.has_period, lat.seed),
            corner_gaussian3(iadd(x0, 1), iadd(y0, 1), iadd(z0, 1), lat.period, lat.has_period, lat.seed),
            sx,
        );
        let raw = lerp(lerp(x00, x10, sy), lerp(x01, x11, sy), sz);
        let norm = sqrt(grain_axis(sx) * grain_axis(sy) * grain_axis(sz));
        return raw / norm;
    }
    let n00 = corner_gaussian2(x0, y0, lat.period, lat.has_period, lat.seed);
    let n10 = corner_gaussian2(iadd(x0, 1), y0, lat.period, lat.has_period, lat.seed);
    let n01 = corner_gaussian2(x0, iadd(y0, 1), lat.period, lat.has_period, lat.seed);
    let n11 = corner_gaussian2(iadd(x0, 1), iadd(y0, 1), lat.period, lat.has_period, lat.seed);
    let raw = lerp(lerp(n00, n10, sx), lerp(n01, n11, sx), sy);
    let norm = sqrt(grain_axis(sx) * grain_axis(sy));
    return raw / norm;
}

fn fractal_loop(basis: u32, x: f32, y: f32, z: f32, fin: FractalIn, dim3: bool) -> Field {
    var octaves = fin.octaves;
    if (fin.mode == 0u) {
        octaves = 1u;
    }
    if (octaves < 1u) {
        octaves = 1u;
    }
    var freq = fin.scale;
    let has_period = fin.tileable;
    var period = period_from_scale(fin.scale);
    let lac_step = lac_int(fin.lacunarity);
    var amp = 1.0;
    var sum = 0.0;
    var norm = 0.0;
    var primary = Field(0.0, 0u, 0u, 0u, 0u);
    var seen = false;
    for (var i = 0u; i < octaves; i = i + 1u) {
        let lat = Lattice(x * freq, y * freq, z * freq, period, has_period, fin.seed + i);
        var n = 0.0;
        if (basis == 3u) {
            let cell = worley_sample(lat, dim3);
            if (!seen) {
                primary = cell;
                seen = true;
            }
            n = cell.value;
        } else if (basis == 0u) {
            n = value_sample(lat, dim3);
        } else if (basis == 2u) {
            n = simplex_sample(lat, dim3);
        } else if (basis == 4u) {
            n = white_sample(lat, dim3);
        } else if (basis == 5u) {
            n = gaussian_sample(lat, dim3);
        } else if (basis == 6u) {
            n = clamp(0.5 + grain_lattice_sample(lat, dim3) * bitcast<f32>(INV_5_BITS), 0.0, 1.0);
        } else {
            n = perlin_sample(lat, dim3);
        }
        let shaped = shape_fractal(fin.mode, n);
        sum = sum + shaped * amp;
        norm = norm + amp;
        amp = amp * fin.persistence;
        if (i + 1u == octaves) {
            break;
        }
        if (has_period != 0u) {
            let next = next_period(period, lac_step);
            period = next;
            freq = f32(next);
        } else {
            freq = freq * fin.lacunarity;
        }
    }
    var value = 0.0;
    if (norm > 0.0) {
        value = clamp(sum / norm, 0.0, 1.0);
    }
    if (basis == 3u) {
        primary.value = value;
        return primary;
    }
    return Field(value, 0u, 0u, 0u, 0u);
}

fn main_fractal_seeded(seed: u32) -> FractalIn {
    return FractalIn(
        params.size.w,
        params.seed_pack.y,
        seed,
        params.field.x,
        params.frac.x,
        params.frac.y,
        params.flags.x,
    );
}

fn main_fractal() -> FractalIn {
    return main_fractal_seeded(params.seed_pack.x);
}
