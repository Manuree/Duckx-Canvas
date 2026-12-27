//! Custom WGSL compute shader node runner & Naga validator (Task 11).
//!
//! Validates user WGSL with `naga` BEFORE touching `wgpu` so syntax/type errors return clear
//! line-numbered diagnostics without panicking the GPU device.

#[cfg(feature = "gpu-shader")]
use std::sync::OnceLock;

/// Maximum supported shader output dimension on either axis.
pub const MAX_SHADER_DIM: u32 = 8192;

/// Uniforms bound to `@group(0) @binding(3)` in the standard Duckx WGSL compute ABI.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShaderUniforms {
    pub width: u32,
    pub height: u32,
    pub has_a: u32,
    pub has_b: u32,
    pub p0: f32,
    pub p1: f32,
    pub p2: f32,
    pub p3: f32,
}

#[cfg(feature = "gpu-shader")]
fn encode_uniforms(u: &ShaderUniforms) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[0..4].copy_from_slice(&u.width.to_le_bytes());
    out[4..8].copy_from_slice(&u.height.to_le_bytes());
    out[8..12].copy_from_slice(&u.has_a.to_le_bytes());
    out[12..16].copy_from_slice(&u.has_b.to_le_bytes());
    out[16..20].copy_from_slice(&u.p0.to_le_bytes());
    out[20..24].copy_from_slice(&u.p1.to_le_bytes());
    out[24..28].copy_from_slice(&u.p2.to_le_bytes());
    out[28..32].copy_from_slice(&u.p3.to_le_bytes());
    out
}

/// Default WGSL compute shader template demonstrating the Duckx ABI.
pub const DEFAULT_WGSL_SHADER_CODE: &str = r#"
@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= uniforms.width || gid.y >= uniforms.height) {
        return;
    }
    let idx = gid.y * uniforms.width + gid.x;
    var color = vec4<f32>(
        f32(gid.x) / max(1.0, f32(uniforms.width)),
        f32(gid.y) / max(1.0, f32(uniforms.height)),
        uniforms.p0,
        1.0,
    );
    if (uniforms.has_a != 0u) {
        color = unpack_rgba(input_a[idx]);
        color = vec4<f32>(color.rgb * max(0.0, 1.0 + uniforms.p0), color.a);
    }
    output[idx] = pack_rgba(color);
}
"#;

const WGSL_PRELUDE: &str = r#"
struct ShaderUniforms {
    width: u32,
    height: u32,
    has_a: u32,
    has_b: u32,
    p0: f32,
    p1: f32,
    p2: f32,
    p3: f32,
};

@group(0) @binding(0) var<storage, read> input_a: array<u32>;
@group(0) @binding(1) var<storage, read> input_b: array<u32>;
@group(0) @binding(2) var<storage, read_write> output: array<u32>;
@group(0) @binding(3) var<uniform> uniforms: ShaderUniforms;

fn unpack_rgba(p: u32) -> vec4<f32> {
    let r = f32(p & 0xffu) / 255.0;
    let g = f32((p >> 8u) & 0xffu) / 255.0;
    let b = f32((p >> 16u) & 0xffu) / 255.0;
    let a = f32((p >> 24u) & 0xffu) / 255.0;
    return vec4<f32>(r, g, b, a);
}

fn pack_rgba(c: vec4<f32>) -> u32 {
    let clamped = clamp(c, vec4<f32>(0.0), vec4<f32>(1.0));
    let r = u32(round(clamped.r * 255.0));
    let g = u32(round(clamped.g * 255.0));
    let b = u32(round(clamped.b * 255.0));
    let a = u32(round(clamped.a * 255.0));
    return r | (g << 8u) | (b << 16u) | (a << 24u);
}
"#;

/// Prepends the standard Duckx WGSL ABI prelude unless the source already declares `@binding(0)`.
pub fn assemble_wgsl_source(user_code: &str) -> String {
    if user_code.contains("@binding(0)") {
        user_code.to_string()
    } else {
        format!("{WGSL_PRELUDE}\n{user_code}")
    }
}

/// Validates a WGSL compute shader module via `naga` without requiring a GPU adapter.
#[cfg(feature = "gpu-shader")]
pub fn validate_wgsl_shader(user_code: &str, entry_point: &str) -> Result<(), String> {
    let full = assemble_wgsl_source(user_code);
    let module = naga::front::wgsl::parse_str(&full)
        .map_err(|e| format!("WGSL parse error: {}", e.emit_to_string(&full)))?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    );
    validator
        .validate(&module)
        .map_err(|e| format!("WGSL validation error: {e}"))?;
    let ep = if entry_point.trim().is_empty() {
        "main"
    } else {
        entry_point.trim()
    };
    let has_ep = module
        .entry_points
        .iter()
        .any(|e| e.name == ep && e.stage == naga::ShaderStage::Compute);
    if !has_ep {
        return Err(format!(
            "WGSL module does not contain a `@compute` entry point named `{ep}`"
        ));
    }
    Ok(())
}

#[cfg(not(feature = "gpu-shader"))]
pub fn validate_wgsl_shader(_user_code: &str, _entry_point: &str) -> Result<(), String> {
    Err("WGSL shaders require the `gpu-shader` feature on `duckx-render`".to_string())
}

#[cfg(feature = "gpu-shader")]
struct GpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

#[cfg(feature = "gpu-shader")]
fn gpu_context() -> Option<&'static GpuContext> {
    static CTX: OnceLock<Option<GpuContext>> = OnceLock::new();
    CTX.get_or_init(|| {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        Some(GpuContext { device, queue })
    })
    .as_ref()
}

/// Evaluates a WGSL compute shader into an RGBA8 byte buffer (`width * height * 4`).
#[cfg(feature = "gpu-shader")]
#[allow(clippy::too_many_arguments)]
pub fn eval_wgsl_shader(
    user_code: &str,
    entry_point: &str,
    width: u32,
    height: u32,
    input_a: Option<&[u8]>,
    input_b: Option<&[u8]>,
    p0: f32,
    p1: f32,
    p2: f32,
    p3: f32,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > MAX_SHADER_DIM || height > MAX_SHADER_DIM {
        return Err(format!(
            "WGSL shader dimensions {width}x{height} out of range (1..={MAX_SHADER_DIM})"
        ));
    }
    let ep = if entry_point.trim().is_empty() {
        "main"
    } else {
        entry_point.trim()
    };
    validate_wgsl_shader(user_code, ep)?;
    let ctx = gpu_context()
        .ok_or_else(|| "No GPU adapter available to dispatch WGSL compute shader".to_string())?;
    let full = assemble_wgsl_source(user_code);
    let pixel_count = (width as usize) * (height as usize);
    let byte_len = pixel_count * 4;

    let empty = vec![0u8; byte_len];
    let bytes_a = match input_a {
        Some(b) if b.len() == byte_len => b,
        _ => &empty,
    };
    let bytes_b = match input_b {
        Some(b) if b.len() == byte_len => b,
        _ => &empty,
    };
    let uniforms = ShaderUniforms {
        width,
        height,
        has_a: u32::from(input_a.is_some_and(|b| b.len() == byte_len)),
        has_b: u32::from(input_b.is_some_and(|b| b.len() == byte_len)),
        p0,
        p1,
        p2,
        p3,
    };

    let device = &ctx.device;
    let queue = &ctx.queue;
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("duckx-custom-wgsl"),
        source: wgpu::ShaderSource::Wgsl(full.into()),
    });

    let buf_a = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgsl-in-a"),
        size: byte_len as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let buf_b = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgsl-in-b"),
        size: byte_len as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let buf_out = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgsl-out"),
        size: byte_len as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let buf_read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgsl-readback"),
        size: byte_len as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let buf_uni = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgsl-uniforms"),
        size: std::mem::size_of::<ShaderUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    queue.write_buffer(&buf_a, 0, bytes_a);
    queue.write_buffer(&buf_b, 0, bytes_b);
    queue.write_buffer(&buf_uni, 0, &encode_uniforms(&uniforms));

    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wgsl-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wgsl-bg"),
        layout: &bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buf_a.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: buf_b.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: buf_out.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: buf_uni.as_entire_binding(),
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wgsl-pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("wgsl-pipe"),
        layout: Some(&layout),
        module: &shader,
        entry_point: Some(ep),
        compilation_options: Default::default(),
        cache: None,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wgsl-enc"),
    });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("wgsl-pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }
    encoder.copy_buffer_to_buffer(&buf_out, 0, &buf_read, 0, byte_len as u64);
    queue.submit(Some(encoder.finish()));

    let slice = buf_read.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .map_err(|_| "WGSL GPU readback channel disconnected".to_string())?
        .map_err(|e| format!("WGSL GPU readback failed: {e}"))?;
    let data = {
        let view = slice
            .get_mapped_range()
            .map_err(|e| format!("WGSL GPU map range failed: {e}"))?;
        view.to_vec()
    };
    buf_read.unmap();
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn naga_validates_default_shader_and_rejects_broken_wgsl() {
        assert!(validate_wgsl_shader(DEFAULT_WGSL_SHADER_CODE, "main").is_ok());
        let err = validate_wgsl_shader("fn main() { let x = ; }", "main").unwrap_err();
        assert!(err.contains("WGSL parse error"));
        let ep_err = validate_wgsl_shader(DEFAULT_WGSL_SHADER_CODE, "missing_entry").unwrap_err();
        assert!(ep_err.contains("missing_entry"));
    }
}
