// Box average of f x f blocks; partial edge blocks average valid pixels.
// a = (src width, src height, dst width, dst height), b = (f, -, -, -).
@group(0) @binding(1) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<f32>>;

@compute @workgroup_size(16, 16, 1)
fn downsample(@builtin(global_invocation_id) gid: vec3<u32>) {
    let sw = params.a.x;
    let sh = params.a.y;
    let ow = params.a.z;
    if (gid.x >= ow || gid.y >= params.a.w) {
        return;
    }
    let f = params.b.x;
    let x0 = gid.x * f;
    let y0 = gid.y * f;
    let x1 = min(x0 + f, sw);
    let y1 = min(y0 + f, sh);
    var sum = vec4<f32>(0.0);
    for (var y = y0; y < y1; y = y + 1u) {
        for (var x = x0; x < x1; x = x + 1u) {
            sum = sum + src[y * sw + x];
        }
    }
    let count = f32((y1 - y0) * (x1 - x0));
    dst[gid.y * ow + gid.x] = sum / count;
}
