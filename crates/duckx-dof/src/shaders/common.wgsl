// Shared by every Duckx DOF compute shader. Each pass reads its own fields
// from this 64-byte uniform block (see `Params` in gpu.rs).
struct Params {
    a: vec4<u32>,
    b: vec4<u32>,
    c: vec4<f32>,
    d: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;

const NO_SITE: u32 = 0xffffffffu;
