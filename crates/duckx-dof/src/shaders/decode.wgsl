// Straight sRGB RGBA8 to premultiplied working colour.
// a = (width, height, -, -). `lut` holds 256 decode values then 256 alphas.
@group(0) @binding(1) var<storage, read> src: array<u32>;
@group(0) @binding(2) var<storage, read> lut: array<f32>;
@group(0) @binding(3) var<storage, read_write> col: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> rem: array<f32>;

@compute @workgroup_size(16, 16, 1)
fn decode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = params.a.x;
    let h = params.a.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let p = gid.y * w + gid.x;
    let v = src[p];
    let a = lut[256u + ((v >> 24u) & 255u)];
    col[p] = vec4<f32>(
        lut[v & 255u] * a,
        lut[(v >> 8u) & 255u] * a,
        lut[(v >> 16u) & 255u] * a,
        a,
    );
    rem[p] = a;
}
