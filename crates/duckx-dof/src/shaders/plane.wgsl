// The layer's own pixels inside the work rectangle.
// a = (image width, layer id, work width, work height), b = (x0, y0, -, -).
@group(0) @binding(3) var<storage, read> col: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> plane: array<vec4<f32>>;

@compute @workgroup_size(16, 16, 1)
fn layer_plane(@builtin(global_invocation_id) gid: vec3<u32>) {
    let cw = params.a.z;
    if (gid.x >= cw || gid.y >= params.a.w) {
        return;
    }
    let p = (params.b.y + gid.y) * params.a.x + params.b.x + gid.x;
    let c = col[p];
    var out = vec4<f32>(0.0);
    if (c.w > 0.0) {
        let wt = layer_weight(p, params.a.y, c.w);
        if (wt > 0.0) {
            let k = wt / c.w;
            out = vec4<f32>(c.xyz * k, wt);
        }
    }
    plane[gid.y * cw + gid.x] = out;
}
