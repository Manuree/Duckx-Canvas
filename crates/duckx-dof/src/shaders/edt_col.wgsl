// Exact nearest-site transform, column pass: for every pixel, the row of the
// nearest site in its column. A site is a pixel with visible content at or
// behind the current layer. One invocation per column.
// a = (image width, work width, work height, -), b = (x0, y0, -, -).
@group(0) @binding(1) var<storage, read> col: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> rem: array<f32>;
@group(0) @binding(3) var<storage, read_write> col_row: array<u32>;

fn is_site(x: u32, y: u32) -> bool {
    let p = (params.b.y + y) * params.a.x + params.b.x + x;
    return col[p].w - rem[p] > 0.0;
}

@compute @workgroup_size(64, 1, 1)
fn edt_columns(@builtin(global_invocation_id) gid: vec3<u32>) {
    let cw = params.a.y;
    let ch = params.a.z;
    let x = gid.x;
    if (x >= cw) {
        return;
    }
    var last = NO_SITE;
    for (var y = 0u; y < ch; y = y + 1u) {
        if (is_site(x, y)) {
            last = y;
        }
        col_row[y * cw + x] = last;
    }
    last = NO_SITE;
    for (var i = 0u; i < ch; i = i + 1u) {
        let y = ch - 1u - i;
        if (is_site(x, y)) {
            last = y;
        }
        let below = last;
        let above = col_row[y * cw + x];
        var pick = below;
        if (below == NO_SITE) {
            pick = above;
        } else if (above != NO_SITE && y - above <= below - y) {
            pick = above;
        }
        col_row[y * cw + x] = pick;
    }
}
