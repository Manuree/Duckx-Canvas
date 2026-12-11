// Premultiplied working colour to straight sRGB RGBA8 through the encode
// table (65536 bytes packed four per u32). a = (width, height, -, -).
@group(0) @binding(1) var<storage, read> acc: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> table: array<u32>;
@group(0) @binding(3) var<storage, read_write> dst: array<u32>;

fn encode_channel(v: f32) -> u32 {
    let idx = u32(clamp(v, 0.0, 1.0) * 65535.0 + 0.5);
    return (table[idx >> 2u] >> ((idx & 3u) * 8u)) & 255u;
}

@compute @workgroup_size(16, 16, 1)
fn encode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = params.a.x;
    if (gid.x >= w || gid.y >= params.a.y) {
        return;
    }
    let p = gid.y * w + gid.x;
    let px = acc[p];
    let a = clamp(px.w, 0.0, 1.0);
    if (a <= 1.0 / 512.0) {
        dst[p] = 0u;
        return;
    }
    let inv = 1.0 / a;
    let r = encode_channel(px.x * inv);
    let g = encode_channel(px.y * inv);
    let b = encode_channel(px.z * inv);
    let alpha = u32(floor(a * 255.0 + 0.5));
    dst[p] = r | (g << 8u) | (b << 16u) | (alpha << 24u);
}
