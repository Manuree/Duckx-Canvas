// Per-pixel layer split: low byte = first layer, next byte = second layer
// (255 = none), `share` = fraction of the pixel's alpha in the first layer.
@group(0) @binding(1) var<storage, read> ids: array<u32>;
@group(0) @binding(2) var<storage, read> share: array<f32>;

fn layer_weight(p: u32, id: u32, a: f32) -> f32 {
    let s = ids[p];
    if ((s & 255u) == id) {
        return a * share[p];
    }
    if (((s >> 8u) & 255u) == id) {
        return a * (1.0 - share[p]);
    }
    return 0.0;
}
