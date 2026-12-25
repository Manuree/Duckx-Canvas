// duckx-noise-shader patterns
// Clouds, marble, wood, and grunge. Each one calls the shared octave loop.

struct FreqPeriod {
    freq: f32,
    period: u32,
    has_period: u32,
}

fn saturating_mul_u(a: u32, b: u32) -> u32 {
    if (b != 0u && a > (0xffffffffu / b)) {
        return 0xffffffffu;
    }
    return a * b;
}

fn scaled_freq(mul: u32) -> FreqPeriod {
    if (params.flags.x != 0u) {
        let base = f32_to_u32_sat(max(round_away(params.field.x), 1.0));
        let period = max(saturating_mul_u(base, mul), 1u);
        return FreqPeriod(f32(period), period, 1u);
    }
    return FreqPeriod(params.field.x * f32(mul), 0u, 0u);
}

fn clouds(x: f32, y: f32, z: f32, dim3: bool, seed: u32) -> f32 {
    let n = fractal_loop(1u, x, y, z, main_fractal_seeded(seed), dim3).value;
    let soft = fade_cubic(n);
    let puff = abs(n * 2.0 - 1.0);
    return clamp(soft * bitcast<f32>(0x3f333333u) + puff * bitcast<f32>(0x3e99999au), 0.0, 1.0);
}

fn vein_freq() -> f32 {
    if (params.flags.x != 0u) {
        return max(round_away(params.field.x), 1.0);
    }
    return max(params.field.x, bitcast<f32>(0x3a83126fu));
}

fn marble(x: f32, y: f32, z: f32, dim3: bool, seed: u32) -> f32 {
    let n = fractal_loop(1u, x, y, z, main_fractal_seeded(seed), dim3).value;
    var along = x + y;
    if (dim3) {
        along = along + z;
    }
    let turns = along * vein_freq() + (n - 0.5) * 2.0;
    return sin_turns(turns) * 0.5 + 0.5;
}

fn wood(x: f32, y: f32, z: f32, dim3: bool, seed: u32) -> f32 {
    let grain = fractal_loop(1u, x, y, z, main_fractal_seeded(seed), dim3).value;
    var turns = 0.0;
    if (params.flags.x != 0u) {
        let sx = sin_turns(x);
        let sy = sin_turns(y);
        let radial = sqrt(sx * sx + sy * sy);
        var axial = 0.0;
        if (dim3) {
            axial = sin_turns(z);
        }
        turns = radial * params.field.x + axial * bitcast<f32>(0x3eb33333u) + (grain - 0.5) * 0.5;
    } else {
        let dx = x - 0.5;
        let dy = y - 0.5;
        let radial = sqrt(dx * dx + dy * dy);
        var axial = 0.0;
        if (dim3) {
            axial = z;
        }
        turns = radial * params.field.x + axial * params.field.x * bitcast<f32>(0x3e19999au) + (grain - 0.5) * bitcast<f32>(0x3eb33333u);
    }
    return sin_turns(turns) * 0.5 + 0.5;
}

fn grunge(x: f32, y: f32, z: f32, dim3: bool, seed: u32) -> Field {
    let blotch = fractal_loop(1u, x, y, z, main_fractal_seeded(seed), dim3).value;
    let cells_fp = scaled_freq(2u);
    let cells = worley_sample(
        Lattice(
            x * cells_fp.freq,
            y * cells_fp.freq,
            z * cells_fp.freq,
            cells_fp.period,
            cells_fp.has_period,
            seed + 2u,
        ),
        dim3,
    );
    let speck_fp = scaled_freq(4u);
    let speckle = value_sample(
        Lattice(
            x * speck_fp.freq,
            y * speck_fp.freq,
            z * speck_fp.freq,
            speck_fp.period,
            speck_fp.has_period,
            seed + 99u,
        ),
        dim3,
    );
    let mixed = blotch * bitcast<f32>(0x3f147ae1u) + cells.value * bitcast<f32>(0x3e8a3d71u) + speckle * bitcast<f32>(0x3e19999au);
    let value = clamp((mixed - 0.5) * bitcast<f32>(0x3fb9999au) + 0.5, 0.0, 1.0);
    return Field(value, cells.cell_id, cells.r, cells.g, cells.b);
}

fn film_grain(x: f32, y: f32, z: f32, dim3: bool, seed: u32) -> f32 {
    let fin = main_fractal_seeded(seed);
    if (fin.mode != 0u && fin.mode != 1u) {
        return fractal_loop(6u, x, y, z, fin, dim3).value;
    }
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
    var norm_sq = 0.0;
    for (var i = 0u; i < octaves; i = i + 1u) {
        let lat = Lattice(x * freq, y * freq, z * freq, period, has_period, seed + i);
        let g = grain_lattice_sample(lat, dim3);
        sum = sum + g * amp;
        norm_sq = norm_sq + amp * amp;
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
    var g = 0.0;
    if (norm_sq > 0.0) {
        g = sum / sqrt(norm_sq);
    }
    return clamp(0.5 + g * bitcast<f32>(INV_5_BITS), 0.0, 1.0);
}
