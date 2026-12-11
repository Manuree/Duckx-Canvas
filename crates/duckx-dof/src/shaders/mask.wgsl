// Marks the pixels the layer covers. a = (width, height, -, -).
@group(0) @binding(1) var<storage, read> plane: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> mask: array<u32>;

@compute @workgroup_size(16, 16, 1)
fn own_mask(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = params.a.x;
    if (gid.x >= w || gid.y >= params.a.y) {
        return;
    }
    let q = gid.y * w + gid.x;
    mask[q] = select(0u, 1u, plane[q].w > 0.0);
}
