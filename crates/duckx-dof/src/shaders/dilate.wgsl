// One step of a separable square dilation: ORs the pixels `step` away on
// one axis. Steps 1, 2, 4, ... then the remainder give any exact radius.
// a = (width, height, step, axis: 0 = x, 1 = y).
@group(0) @binding(1) var<storage, read> src: array<u32>;
@group(0) @binding(2) var<storage, read_write> dst: array<u32>;

@compute @workgroup_size(16, 16, 1)
fn dilate(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = params.a.x;
    let h = params.a.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let step = params.a.z;
    let q = gid.y * w + gid.x;
    var v = src[q];
    if (params.a.w == 0u) {
        if (gid.x >= step) {
            v = v | src[q - step];
        }
        if (gid.x + step < w) {
            v = v | src[q + step];
        }
    } else {
        if (gid.y >= step) {
            v = v | src[q - step * w];
        }
        if (gid.y + step < h) {
            v = v | src[q + step * w];
        }
    }
    dst[q] = v;
}
