// Row prefix sums of the clamp-to-edge padded image, in tiles of 256 so f32
// keeps its precision. `pre[q]` = sum of the tile's pixels before q,
// `tot` = whole-tile sum.
// a = (width, height, pad, padded width), b = (tiles per row, -, -, -).
@group(0) @binding(1) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> pre: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> tot: array<vec4<f32>>;

var<workgroup> scan: array<vec4<f32>, 256>;

@compute @workgroup_size(256, 1, 1)
fn prefix(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let w = params.a.x;
    let pad = params.a.z;
    let pw = params.a.w;
    let tile = wid.x;
    let row = wid.y;
    let q = tile * 256u + lid;
    var v = vec4<f32>(0.0);
    if (q < pw) {
        let sx = u32(clamp(i32(q) - i32(pad), 0, i32(w) - 1));
        v = src[row * w + sx];
    }
    scan[lid] = v;
    workgroupBarrier();
    for (var off = 1u; off < 256u; off = off * 2u) {
        var add = vec4<f32>(0.0);
        if (lid >= off) {
            add = scan[lid - off];
        }
        workgroupBarrier();
        scan[lid] = scan[lid] + add;
        workgroupBarrier();
    }
    let inclusive = scan[lid];
    if (q < pw) {
        pre[row * pw + q] = inclusive - v;
    }
    if (lid == 255u) {
        tot[row * params.b.x + tile] = inclusive;
    }
}
