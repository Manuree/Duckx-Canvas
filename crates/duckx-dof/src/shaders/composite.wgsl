// Premultiplied "over" of a layer (covering the work rectangle) onto acc.
// a = (image width, -, work width, work height), b = (x0, y0, -, -).
@group(0) @binding(1) var<storage, read> layer: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> acc: array<vec4<f32>>;

@compute @workgroup_size(16, 16, 1)
fn composite(@builtin(global_invocation_id) gid: vec3<u32>) {
    let cw = params.a.z;
    if (gid.x >= cw || gid.y >= params.a.w) {
        return;
    }
    let s = layer[gid.y * cw + gid.x];
    let p = (params.b.y + gid.y) * params.a.x + params.b.x + gid.x;
    acc[p] = acc[p] * (1.0 - s.w) + s;
}
