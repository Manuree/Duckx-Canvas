// Bilinear upsample by an integer factor, clamped to the source area.
// a = (src width, src height, dst width, dst height), c = (f, -, -, -).
@group(0) @binding(1) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<f32>>;

@compute @workgroup_size(16, 16, 1)
fn upsample(@builtin(global_invocation_id) gid: vec3<u32>) {
    let sw = params.a.x;
    let sh = params.a.y;
    let w = params.a.z;
    if (gid.x >= w || gid.y >= params.a.w) {
        return;
    }
    let f = params.c.x;
    let sy = clamp((f32(gid.y) + 0.5) / f - 0.5, 0.0, f32(sh) - 1.0);
    let sx = clamp((f32(gid.x) + 0.5) / f - 0.5, 0.0, f32(sw) - 1.0);
    let y0 = u32(floor(sy));
    let x0 = u32(floor(sx));
    let y1 = min(y0 + 1u, sh - 1u);
    let x1 = min(x0 + 1u, sw - 1u);
    let ty = sy - f32(y0);
    let tx = sx - f32(x0);
    let a = src[y0 * sw + x0];
    let b = src[y0 * sw + x1];
    let c = src[y1 * sw + x0];
    let d = src[y1 * sw + x1];
    let top = a + (b - a) * tx;
    let bottom = c + (d - c) * tx;
    dst[gid.y * w + gid.x] = top + (bottom - top) * ty;
}
