// Exact nearest-site transform, row pass: the lower envelope of the
// parabolas (x - q)^2 + g(q) per row (Felzenszwalb and Huttenlocher).
// One invocation per row; `env_v` and `env_z` are per-row scratch.
// a = (work width, work height, -, -).
@group(0) @binding(1) var<storage, read> col_row: array<u32>;
@group(0) @binding(2) var<storage, read_write> env_v: array<u32>;
@group(0) @binding(3) var<storage, read_write> env_z: array<f32>;
@group(0) @binding(4) var<storage, read_write> nearest: array<u32>;

fn g_of(row: u32, y: u32, q: u32) -> i32 {
    let d = i32(col_row[row + q]) - i32(y);
    return d * d;
}

@compute @workgroup_size(64, 1, 1)
fn edt_rows(@builtin(global_invocation_id) gid: vec3<u32>) {
    let cw = params.a.x;
    let ch = params.a.y;
    let y = gid.x;
    if (y >= ch) {
        return;
    }
    let row = y * cw;
    let vb = y * cw;
    let zb = y * (cw + 1u);
    var n = 0u;
    for (var q = 0u; q < cw; q = q + 1u) {
        if (col_row[row + q] == NO_SITE) {
            continue;
        }
        let gq = g_of(row, y, q);
        loop {
            if (n == 0u) {
                env_v[vb] = q;
                env_z[zb] = -1.0e30;
                n = 1u;
                break;
            }
            let p = env_v[vb + n - 1u];
            let gp = g_of(row, y, p);
            let s = f32(gq - gp) / f32(2 * (i32(q) - i32(p))) + f32(q + p) * 0.5;
            if (s <= env_z[zb + n - 1u]) {
                n = n - 1u;
                continue;
            }
            env_v[vb + n] = q;
            env_z[zb + n] = s;
            n = n + 1u;
            break;
        }
    }
    if (n == 0u) {
        for (var x = 0u; x < cw; x = x + 1u) {
            nearest[row + x] = NO_SITE;
        }
        return;
    }
    var k = 0u;
    for (var x = 0u; x < cw; x = x + 1u) {
        loop {
            if (k + 1u >= n || env_z[zb + k + 1u] >= f32(x)) {
                break;
            }
            k = k + 1u;
        }
        let sx = env_v[vb + k];
        nearest[row + x] = col_row[row + sx] * cw + sx;
    }
}
