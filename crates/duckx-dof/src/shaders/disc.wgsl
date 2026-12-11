// Exact disc blur: each horizontal strip of the disc is a box of the same
// area on row y + dy, read from the tiled prefix sums with exact
// fractional ends. a = (width, height, pad, padded width),
// b = (tiles per row, slice count, -, -), c = (1 / disc area, -, -, -).
struct Slice {
    dy: i32,
    hi: i32,
    lo: i32,
    pad0: i32,
    t: f32,
    s: f32,
    pad1: f32,
    pad2: f32,
}

@group(0) @binding(1) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> pre: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> tot: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> slices: array<Slice>;
@group(0) @binding(5) var<storage, read_write> dst: array<vec4<f32>>;

fn padded_value(row: u32, q: i32) -> vec4<f32> {
    let w = i32(params.a.x);
    let sx = clamp(q - i32(params.a.z), 0, w - 1);
    return src[row * params.a.x + u32(sx)];
}

// Sum of padded pixels in [lo, hi) of one row; lo and hi are less than one
// tile apart.
fn run_sum(row: u32, lo: i32, hi: i32) -> vec4<f32> {
    let base = row * params.a.w;
    let el = pre[base + u32(lo)];
    let eh = pre[base + u32(hi)];
    let tl = lo / 256;
    if (tl == hi / 256) {
        return eh - el;
    }
    return eh + (tot[row * params.b.x + u32(tl)] - el);
}

@compute @workgroup_size(16, 16, 1)
fn disc(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = params.a.x;
    let h = params.a.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let pad = i32(params.a.z);
    let x = i32(gid.x);
    let y = i32(gid.y);
    var acc = vec4<f32>(0.0);
    for (var i = 0u; i < params.b.y; i = i + 1u) {
        let sl = slices[i];
        let row = u32(clamp(y + sl.dy, 0, i32(h) - 1));
        let hi = pad + sl.hi + x;
        let lo = pad + sl.lo + x;
        acc = acc + run_sum(row, lo, hi) + sl.t * padded_value(row, hi) - sl.s * padded_value(row, lo);
    }
    dst[gid.y * w + gid.x] = acc * params.c.x;
}
