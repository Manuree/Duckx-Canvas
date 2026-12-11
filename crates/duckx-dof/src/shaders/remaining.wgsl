// Subtracts this layer's weight from the not-yet-composited weight.
// a = (image width, layer id, rect width, rect height), b = (x0, y0, -, -).
@group(0) @binding(3) var<storage, read> col: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> rem: array<f32>;

@compute @workgroup_size(16, 16, 1)
fn remaining(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.a.z || gid.y >= params.a.w) {
        return;
    }
    let p = (params.b.y + gid.y) * params.a.x + params.b.x + gid.x;
    rem[p] = rem[p] - layer_weight(p, params.a.y, col[p].w);
}
