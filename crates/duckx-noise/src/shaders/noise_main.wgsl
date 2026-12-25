// duckx-noise-shader main
// External warp, self-warp, post shape, and the 16x16 compute entry.

fn lerp4(a: vec4<f32>, b: vec4<f32>, t: f32) -> vec4<f32> {
    return a + (b - a) * t;
}

fn warp_texel(ix: i32, iy: i32, tileable: bool) -> vec4<f32> {
    let w = i32(params.warp_pack.x);
    let h = i32(params.warp_pack.y);
    var sx = 0;
    var sy = 0;
    if (tileable) {
        sx = rem_euclid_i(ix, w);
        sy = rem_euclid_i(iy, h);
    } else {
        sx = clamp(ix, 0, w - 1);
        sy = clamp(iy, 0, h - 1);
    }
    let p = warp_px[u32(sy) * params.warp_pack.x + u32(sx)];
    return vec4<f32>(
        f32(p & 255u),
        f32((p >> 8u) & 255u),
        f32((p >> 16u) & 255u),
        f32((p >> 24u) & 255u),
    );
}

fn bilinear(u: f32, v: f32, tileable: bool) -> vec4<f32> {
    let x = u * f32(params.warp_pack.x) - 0.5;
    let y = v * f32(params.warp_pack.y) - 0.5;
    let x0 = floor_i32(x);
    let y0 = floor_i32(y);
    let tx = clamp(x - f32(x0), 0.0, 1.0);
    let ty = clamp(y - f32(y0), 0.0, 1.0);
    let c00 = warp_texel(x0, y0, tileable);
    let c10 = warp_texel(x0 + 1, y0, tileable);
    let c01 = warp_texel(x0, y0 + 1, tileable);
    let c11 = warp_texel(x0 + 1, y0 + 1, tileable);
    return lerp4(lerp4(c00, c10, tx), lerp4(c01, c11, tx), ty);
}

fn external_delta(u: f32, v: f32, tileable: bool) -> vec2<f32> {
    var strength = params.post.w;
    if (!is_finite_f(strength)) {
        strength = 0.0;
    }
    if (strength == 0.0 || params.warp_pack.x == 0u || params.warp_pack.y == 0u) {
        return vec2<f32>(0.0, 0.0);
    }
    var su = u;
    var sv = v;
    if (tileable) {
        su = wrap01(u);
        sv = wrap01(v);
    } else {
        su = clamp(u, 0.0, 1.0);
        sv = clamp(v, 0.0, 1.0);
    }
    let px = bilinear(su, sv, tileable);
    let scale = strength * (px.w / 255.0);
    let rx = (px.x - 128.0) / 128.0;
    let gy = (px.y - 128.0) / 128.0;
    return vec2<f32>(rx * scale, gy * scale);
}

fn apply_self(x_in: f32, y_in: f32, z_in: f32, dim3: bool) -> vec3<f32> {
    let strength = params.frac.w;
    if (strength == 0.0) {
        return vec3<f32>(x_in, y_in, z_in);
    }
    var fin = main_fractal();
    fin.mode = 1u;
    fin.scale = params.post.x;
    fin.seed = params.seed_pack.x + 0x1000u;
    let nx = fractal_loop(1u, x_in, y_in, z_in, fin, dim3).value;
    fin.seed = params.seed_pack.x + 0x2000u;
    let ny = fractal_loop(1u, x_in, y_in, z_in, fin, dim3).value;
    var nz = 0.0;
    if (dim3) {
        fin.seed = params.seed_pack.x + 0x3000u;
        nz = fractal_loop(1u, x_in, y_in, z_in, fin, dim3).value;
    }
    var x = x_in + (nx - 0.5) * 2.0 * strength;
    var y = y_in + (ny - 0.5) * 2.0 * strength;
    var z = z_in;
    if (dim3) {
        z = z_in + (nz - 0.5) * 2.0 * strength;
    }
    if (params.flags.x != 0u) {
        x = wrap01(x);
        y = wrap01(y);
        z = wrap01(z);
    }
    return vec3<f32>(x, y, z);
}

fn dispatch_kind(x: f32, y: f32, z: f32, dim3: bool, seed: u32) -> Field {
    let kind = params.size.z;
    let fin = main_fractal_seeded(seed);
    if (kind == 0u) {
        return Field(fractal_loop(0u, x, y, z, fin, dim3).value, 0u, 0u, 0u, 0u);
    }
    if (kind == 2u) {
        return Field(fractal_loop(2u, x, y, z, fin, dim3).value, 0u, 0u, 0u, 0u);
    }
    if (kind == 3u) {
        var worley_fin = fin;
        if (params.seed_pack.w == 4u) {
            worley_fin.mode = 0u;
            worley_fin.octaves = 1u;
        }
        return fractal_loop(3u, x, y, z, worley_fin, dim3);
    }
    if (kind == 4u) {
        return Field(clouds(x, y, z, dim3, seed), 0u, 0u, 0u, 0u);
    }
    if (kind == 5u) {
        return Field(marble(x, y, z, dim3, seed), 0u, 0u, 0u, 0u);
    }
    if (kind == 6u) {
        return Field(wood(x, y, z, dim3, seed), 0u, 0u, 0u, 0u);
    }
    if (kind == 7u) {
        return grunge(x, y, z, dim3, seed);
    }
    if (kind == 8u) {
        return Field(fractal_loop(4u, x, y, z, fin, dim3).value, 0u, 0u, 0u, 0u);
    }
    if (kind == 9u) {
        return Field(fractal_loop(5u, x, y, z, fin, dim3).value, 0u, 0u, 0u, 0u);
    }
    if (kind == 10u) {
        return Field(film_grain(x, y, z, dim3, seed), 0u, 0u, 0u, 0u);
    }
    return Field(fractal_loop(1u, x, y, z, fin, dim3).value, 0u, 0u, 0u, 0u);
}

// `shape_value`: finite clamp, invert, then contrast and brightness, then clamp.
fn shape_value(v_in: f32) -> f32 {
    var v = 0.0;
    if (is_finite_f(v_in)) {
        v = clamp(v_in, 0.0, 1.0);
    }
    if (params.flags.z != 0u) {
        v = 1.0 - v;
    }
    v = (v - 0.5) * params.post.y + 0.5 + params.post.z;
    return clamp(v, 0.0, 1.0);
}

fn ramp_ch(a: f32, b: f32, t: f32) -> u32 {
    return u32(clamp(round_away(a + (b - a) * t), 0.0, 255.0));
}

fn colorize(sample: Field) -> vec4<u32> {
    if (params.flags.w == 1u) {
        let t = clamp(sample.value, 0.0, 1.0);
        return vec4<u32>(
            ramp_ch(params.ramp_a.x, params.ramp_b.x, t),
            ramp_ch(params.ramp_a.y, params.ramp_b.y, t),
            ramp_ch(params.ramp_a.z, params.ramp_b.z, t),
            ramp_ch(params.ramp_a.w, params.ramp_b.w, t),
        );
    }
    if (params.flags.w == 2u || params.flags.w == 3u) {
        return vec4<u32>(sample.r, sample.g, sample.b, 255u);
    }
    let g = unit_to_u8(sample.value);
    return vec4<u32>(g, g, g, 255u);
}

fn pack_rgba(c: vec4<u32>) -> u32 {
    return (c.x & 255u) | ((c.y & 255u) << 8u) | ((c.z & 255u) << 16u) | ((c.w & 255u) << 24u);
}

fn eval_uv(u: f32, v: f32, warp_u: f32, warp_v: f32) -> Field {
    let tileable = params.flags.x != 0u;
    let dim3 = params.flags.y != 0u;
    let u_raw = prep_coord(u, tileable);
    let v_raw = prep_coord(v, tileable);
    var x = u_raw + params.field.y;
    var y = v_raw + params.field.z;
    var z = 0.0;
    if (dim3) {
        z = prep_coord(params.field.w, tileable);
    }
    if (params.warp_pack.z != 0u) {
        let delta = external_delta(warp_u, warp_v, tileable);
        x = x + delta.x;
        y = y + delta.y;
        if (tileable) {
            x = wrap01(x);
            y = wrap01(y);
        }
    }
    let warped = apply_self(x, y, z, dim3);
    var sample = dispatch_kind(warped.x, warped.y, warped.z, dim3, params.seed_pack.x);
    sample.value = shape_value(sample.value);
    let kind = params.size.z;
    if (params.flags.w == 3u) {
        let g_val = shape_value(dispatch_kind(warped.x, warped.y, warped.z, dim3, params.seed_pack.x + RGB_SEED_G).value);
        let b_val = shape_value(dispatch_kind(warped.x, warped.y, warped.z, dim3, params.seed_pack.x + RGB_SEED_B).value);
        sample.r = unit_to_u8(sample.value);
        sample.g = unit_to_u8(g_val);
        sample.b = unit_to_u8(b_val);
        if (kind != 3u && kind != 7u) {
            sample.cell_id = 0u;
        }
    } else if (kind != 3u && kind != 7u) {
        let g = unit_to_u8(sample.value);
        sample.r = g;
        sample.g = g;
        sample.b = g;
        sample.cell_id = 0u;
    }
    return sample;
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= params.size.x || y >= params.size.y) {
        return;
    }
    let w = f32(params.size.x);
    let h = f32(params.size.y);
    let min_dim = max(min(w, h), 1.0);
    let u_norm = (f32(x) + 0.5) / w;
    let v_norm = (f32(y) + 0.5) / h;
    var u = (f32(x) + 0.5) / min_dim;
    var v = (f32(y) + 0.5) / min_dim;
    if (params.flags.x != 0u) {
        let span_x = max(round_away(w / min_dim), 1.0);
        let span_y = max(round_away(h / min_dim), 1.0);
        u = u_norm * span_x;
        v = v_norm * span_y;
    }
    let sample = eval_uv(u, v, u_norm, v_norm);
    out_px[y * params.size.x + x] = pack_rgba(colorize(sample));
}
