// Paints the layer underneath nearer layers from the nearest visible pixel
// at or behind it, inside the dilated region.
// a = (image width, layer id, work width, work height), b = (x0, y0, -, -).
@group(0) @binding(3) var<storage, read> col: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> rem: array<f32>;
@group(0) @binding(5) var<storage, read> region: array<u32>;
@group(0) @binding(6) var<storage, read> nearest: array<u32>;
@group(0) @binding(7) var<storage, read_write> plane: array<vec4<f32>>;

@compute @workgroup_size(16, 16, 1)
fn fill(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = params.a.x;
    let cw = params.a.z;
    if (gid.x >= cw || gid.y >= params.a.w) {
        return;
    }
    let q = gid.y * cw + gid.x;
    if (region[q] == 0u) {
        return;
    }
    let p = (params.b.y + gid.y) * w + params.b.x + gid.x;
    let cover = rem[p];
    let nq = nearest[q];
    if (cover <= 0.0 || nq == NO_SITE) {
        return;
    }
    let gq = (params.b.y + nq / cw) * w + params.b.x + nq % cw;
    let c = col[gq];
    let behind = max(c.w - rem[gq], 0.0);
    if (c.w <= 0.0 || behind <= 0.0) {
        return;
    }
    let s = clamp(layer_weight(gq, params.a.y, c.w) / behind, 0.0, 1.0);
    if (s <= 0.0) {
        return;
    }
    let k = cover * s / c.w;
    plane[q] = plane[q] + vec4<f32>(c.xyz * k, cover * s);
}
