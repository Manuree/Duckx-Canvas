//! wgpu compute backend.
//!
//! One 16x16 dispatch writes packed RGBA8. The shader is the CPU field
//! (`eval_prepared` and the basis modules), not a second noise. The device,
//! queue, and pipeline are created once. A missing adapter, an image past
//! the device limit, out of memory, a validation error, device loss, a
//! timeout, or a panic inside wgpu falls back to [`crate::CpuBackend`].

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use wgpu::util::DeviceExt;

use crate::{
    CpuBackend, DistanceMetric, FractalMode, NoiseBackend, NoiseColorMode, NoiseDimension,
    NoiseError, NoiseKind, NoiseRenderRequest, NoiseSettings, WorleyFeature,
};

const GPU_TIMEOUT: Duration = Duration::from_secs(60);
const WG: u32 = 16;
const PARAM_WORDS: usize = 36;
const PARAM_BYTES: u64 = 144;

const _: () = assert!(PARAM_WORDS * 4 == PARAM_BYTES as usize);

const SRC_COMMON: &str = include_str!("shaders/common.wgsl");
const SRC_BASIS: &str = include_str!("shaders/basis.wgsl");
const SRC_PATTERNS: &str = include_str!("shaders/patterns.wgsl");
const SRC_MAIN: &str = include_str!("shaders/noise_main.wgsl");

/// WGSL for the one compute pipeline.
pub(crate) fn shader_source() -> String {
    let mut src = String::with_capacity(
        SRC_COMMON.len() + SRC_BASIS.len() + SRC_PATTERNS.len() + SRC_MAIN.len() + 4,
    );
    src.push_str(SRC_COMMON);
    src.push('\n');
    src.push_str(SRC_BASIS);
    src.push('\n');
    src.push_str(SRC_PATTERNS);
    src.push('\n');
    src.push_str(SRC_MAIN);
    src
}

struct GpuFail {
    reason: String,
    fatal: bool,
}

impl GpuFail {
    fn soft(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            fatal: false,
        }
    }

    fn fatal(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            fatal: true,
        }
    }
}

struct GpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    limits: wgpu::Limits,
    info: String,
    broken: std::sync::Arc<AtomicBool>,
    job: Mutex<()>,
}

impl GpuContext {
    fn usable(&self) -> bool {
        !self.broken.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnvMode {
    Default,
    Off,
    Software,
}

fn env_mode() -> EnvMode {
    static MODE: OnceLock<EnvMode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("DUCKX_NOISE_GPU") {
        Ok(value) => match value.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "cpu" | "false" | "no" => EnvMode::Off,
            "software" | "any" => EnvMode::Software,
            _ => EnvMode::Default,
        },
        Err(_) => EnvMode::Default,
    })
}

fn last_fallback_slot() -> &'static Mutex<Option<String>> {
    static SLOT: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn record_fallback(reason: String) {
    log::warn!("duckx-noise: GPU noise fell back to CPU: {reason}");
    let mut slot = last_fallback_slot()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    *slot = Some(reason);
}

/// The last reason a GPU render used the CPU, if one has happened in this process.
pub fn last_gpu_fallback() -> Option<String> {
    last_fallback_slot()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

fn context(allow_software: bool) -> Option<&'static GpuContext> {
    static HARDWARE: OnceLock<Option<GpuContext>> = OnceLock::new();
    static ANY: OnceLock<Option<GpuContext>> = OnceLock::new();
    if env_mode() == EnvMode::Off {
        return None;
    }
    let allow_software = allow_software || env_mode() == EnvMode::Software;
    let cell = if allow_software { &ANY } else { &HARDWARE };
    let ctx = cell
        .get_or_init(
            || match catch_unwind(AssertUnwindSafe(|| create_context(allow_software))) {
                Ok(Ok(ctx)) => {
                    log::info!("duckx-noise: GPU noise on {}", ctx.info);
                    Some(ctx)
                }
                Ok(Err(reason)) => {
                    record_fallback(reason);
                    None
                }
                Err(_) => {
                    record_fallback("GPU initialisation panicked".to_string());
                    None
                }
            },
        )
        .as_ref()?;
    ctx.usable().then_some(ctx)
}

/// Name and API of the noise GPU, when a hardware adapter is available.
///
/// `DUCKX_NOISE_GPU=software` also accepts a software adapter.
/// `DUCKX_NOISE_GPU=off` returns `None`.
pub fn gpu_adapter() -> Option<String> {
    context(false).map(|ctx| ctx.info.clone())
}

fn adapter_rank(info: &wgpu::AdapterInfo) -> (u8, u8) {
    let api = match info.backend {
        wgpu::Backend::Vulkan => 0,
        wgpu::Backend::Dx12 => 1,
        wgpu::Backend::Metal => 2,
        _ => 3,
    };
    let kind = match info.device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    };
    (api, kind)
}

fn limits_ok(limits: &wgpu::Limits) -> bool {
    limits.max_storage_buffers_per_shader_stage >= 2
        && limits.max_uniform_buffers_per_shader_stage >= 1
        && limits.max_compute_workgroup_size_x >= WG
        && limits.max_compute_workgroup_size_y >= WG
        && limits.max_compute_invocations_per_workgroup >= WG * WG
        && limits.max_uniform_buffer_binding_size >= PARAM_BYTES
        && limits.max_storage_buffer_binding_size >= 256
}

fn create_context(allow_software: bool) -> Result<GpuContext, String> {
    let backends = wgpu::Backends::VULKAN | wgpu::Backends::DX12 | wgpu::Backends::METAL;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let mut adapters: Vec<wgpu::Adapter> =
        pollster::block_on(instance.enumerate_adapters(backends))
            .into_iter()
            .filter(|adapter| {
                let info = adapter.get_info();
                (allow_software || info.device_type != wgpu::DeviceType::Cpu)
                    && adapter
                        .get_downlevel_capabilities()
                        .flags
                        .contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
                    && limits_ok(&adapter.limits())
            })
            .collect();
    if adapters.is_empty() {
        return Err("no suitable GPU adapter".to_string());
    }
    adapters.sort_by_key(|adapter| adapter_rank(&adapter.get_info()));
    let mut last_error = String::new();
    for adapter in adapters {
        match open_device(&adapter) {
            Ok(ctx) => return Ok(ctx),
            Err(err) => last_error = err,
        }
    }
    Err(last_error)
}

fn open_device(adapter: &wgpu::Adapter) -> Result<GpuContext, String> {
    let info = adapter.get_info();
    let label = format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type);
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("duckx-noise"),
        required_features: wgpu::Features::empty(),
        required_limits: limits.clone(),
        default_queue: wgpu::QueueDescriptor { label: None },
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .map_err(|err| format!("{label}: device request failed: {err}"))?;

    let broken = std::sync::Arc::new(AtomicBool::new(false));
    {
        let broken = broken.clone();
        device.on_uncaptured_error(std::sync::Arc::new(move |err: wgpu::Error| {
            log::error!("duckx-noise: uncaptured GPU error: {err}");
            broken.store(true, Ordering::Relaxed);
        }));
    }
    {
        let broken = broken.clone();
        device.set_device_lost_callback(move |reason, message| {
            log::error!("duckx-noise: GPU device lost ({reason:?}): {message}");
            broken.store(true, Ordering::Relaxed);
        });
    }

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let source = shader_source();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("duckx-noise"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("duckx-noise"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    if let Some(err) = pollster::block_on(scope.pop()) {
        return Err(format!("{label}: shader pipeline error: {err}"));
    }
    if broken.load(Ordering::Relaxed) {
        return Err(format!("{label}: device reported an error during setup"));
    }
    Ok(GpuContext {
        device,
        queue,
        pipeline,
        limits,
        info: label,
        broken,
        job: Mutex::new(()),
    })
}

/// GPU renderer. [`NoiseBackend::render_rgba8`] uses the CPU when the GPU cannot run.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuBackend {
    allow_software: bool,
}

impl GpuBackend {
    /// Hardware adapters only, unless `DUCKX_NOISE_GPU=software`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Also accepts software adapters such as lavapipe or WARP.
    pub fn with_software_adapters() -> Self {
        Self {
            allow_software: true,
        }
    }

    /// GPU pixels only. `Err` inside the outer `Ok` is why the GPU was not used.
    pub fn render_gpu_only(
        &self,
        req: &NoiseRenderRequest<'_>,
        cancel: &AtomicBool,
    ) -> Result<Result<Option<Vec<u8>>, String>, NoiseError> {
        prepare(req)?;
        if cancel.load(Ordering::Relaxed) {
            return Ok(Ok(None));
        }
        if env_mode() == EnvMode::Off {
            let reason = "DUCKX_NOISE_GPU=off".to_string();
            record_fallback(reason.clone());
            return Ok(Err(reason));
        }
        let Some(ctx) = context(self.allow_software) else {
            return Ok(Err(
                last_gpu_fallback().unwrap_or_else(|| "GPU unavailable".to_string())
            ));
        };
        match run_guarded(ctx, req, cancel) {
            Ok(out) => Ok(Ok(out)),
            Err(fail) => Ok(Err(fail.reason)),
        }
    }
}

/// Tries the GPU, then [`CpuBackend`]. A render does not fail because the GPU cannot run.
#[derive(Clone, Copy, Debug, Default)]
pub struct AutoBackend;

fn prepare(req: &NoiseRenderRequest<'_>) -> Result<(), NoiseError> {
    crate::render::rgba_len(req.width, req.height)?;
    if let Some(warp) = req.warp.as_ref() {
        crate::warp::validate_warp(warp)?;
    }
    Ok(())
}

fn render_with_fallback(
    allow_software: bool,
    req: &NoiseRenderRequest<'_>,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, NoiseError> {
    prepare(req)?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if env_mode() == EnvMode::Off {
        record_fallback("DUCKX_NOISE_GPU=off".to_string());
        return CpuBackend.render_rgba8(req, cancel);
    }
    if let Some(ctx) = context(allow_software)
        && let Ok(out) = run_guarded(ctx, req, cancel)
    {
        return Ok(out);
    }
    if last_gpu_fallback().is_none() {
        record_fallback("GPU unavailable".to_string());
    }
    CpuBackend.render_rgba8(req, cancel)
}

fn run_guarded(
    ctx: &GpuContext,
    req: &NoiseRenderRequest<'_>,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, GpuFail> {
    let result = match catch_unwind(AssertUnwindSafe(|| render_gpu(ctx, req, cancel))) {
        Ok(result) => result,
        Err(_) => Err(GpuFail::fatal("GPU render panicked")),
    };
    if let Err(fail) = &result {
        if fail.fatal {
            ctx.broken.store(true, Ordering::Relaxed);
        }
        record_fallback(fail.reason.clone());
    }
    result
}

impl NoiseBackend for GpuBackend {
    fn render_rgba8(
        &self,
        req: &NoiseRenderRequest<'_>,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, NoiseError> {
        render_with_fallback(self.allow_software, req, cancel)
    }
}

impl NoiseBackend for AutoBackend {
    fn render_rgba8(
        &self,
        req: &NoiseRenderRequest<'_>,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, NoiseError> {
        render_with_fallback(false, req, cancel)
    }
}

fn storage_size(bytes: u64) -> u64 {
    bytes.max(16).next_multiple_of(16)
}

fn put_f32(words: &mut [u32; PARAM_WORDS], index: usize, value: f32) {
    words[index] = value.to_bits();
}

fn kind_code(kind: NoiseKind) -> u32 {
    match kind {
        NoiseKind::Value => 0,
        NoiseKind::Perlin => 1,
        NoiseKind::Simplex => 2,
        NoiseKind::Worley => 3,
        NoiseKind::Clouds => 4,
        NoiseKind::Marble => 5,
        NoiseKind::Wood => 6,
        NoiseKind::Grunge => 7,
        NoiseKind::White => 8,
        NoiseKind::Gaussian => 9,
        NoiseKind::FilmGrain => 10,
    }
}

fn fractal_code(mode: FractalMode) -> u32 {
    match mode {
        FractalMode::Single => 0,
        FractalMode::Fbm => 1,
        FractalMode::Ridged => 2,
        FractalMode::Billow => 3,
        FractalMode::Turbulence => 4,
    }
}

fn metric_code(metric: DistanceMetric) -> u32 {
    match metric {
        DistanceMetric::Euclidean => 0,
        DistanceMetric::Manhattan => 1,
        DistanceMetric::Chebyshev => 2,
    }
}

fn feature_code(feature: WorleyFeature) -> u32 {
    match feature {
        WorleyFeature::F1 => 0,
        WorleyFeature::F2 => 1,
        WorleyFeature::F2MinusF1 => 2,
        WorleyFeature::SmoothF1 => 3,
        WorleyFeature::CellId => 4,
    }
}

fn pack_params(req: &NoiseRenderRequest<'_>, settings: &NoiseSettings) -> [u32; PARAM_WORDS] {
    let mut words = [0_u32; PARAM_WORDS];
    let (dim3, z) = match settings.dimension {
        NoiseDimension::D2 => (false, 0.0),
        NoiseDimension::D3 { z } => (true, z),
    };
    let (color_mode, color_a, color_b) = match settings.color_mode {
        NoiseColorMode::Grayscale => (0, [0_u8; 4], [0_u8; 4]),
        NoiseColorMode::ColorRamp { color_a, color_b } => (1, color_a, color_b),
        NoiseColorMode::CellColor => (2, [0_u8; 4], [0_u8; 4]),
        NoiseColorMode::Rgb => (3, [0_u8; 4], [0_u8; 4]),
    };
    words[0] = req.width;
    words[1] = req.height;
    words[2] = kind_code(settings.kind);
    words[3] = fractal_code(settings.fractal);
    words[4] = u32::from(settings.tileable);
    words[5] = u32::from(dim3);
    words[6] = u32::from(settings.invert);
    words[7] = color_mode;
    words[8] = settings.seed;
    words[9] = u32::from(settings.octaves);
    words[10] = metric_code(settings.metric);
    words[11] = feature_code(settings.worley_feature);
    let external = req.warp.map(|warp| warp.strength).unwrap_or(0.0);
    if let Some(warp) = req.warp {
        words[12] = warp.width;
        words[13] = warp.height;
        words[14] = 1;
    }
    put_f32(&mut words, 16, settings.scale);
    put_f32(&mut words, 17, settings.offset[0]);
    put_f32(&mut words, 18, settings.offset[1]);
    put_f32(&mut words, 19, z);
    put_f32(&mut words, 20, settings.lacunarity);
    put_f32(&mut words, 21, settings.persistence);
    put_f32(&mut words, 22, settings.jitter);
    put_f32(&mut words, 23, settings.warp_strength);
    put_f32(&mut words, 24, settings.warp_scale);
    put_f32(&mut words, 25, settings.contrast);
    put_f32(&mut words, 26, settings.brightness);
    put_f32(&mut words, 27, external);
    for channel in 0..4 {
        put_f32(&mut words, 28 + channel, f32::from(color_a[channel]));
        put_f32(&mut words, 32 + channel, f32::from(color_b[channel]));
    }
    words
}

fn image_bytes(width: u32, height: u32) -> Option<u64> {
    u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|n| n.checked_mul(4))
}

fn check_size(ctx: &GpuContext, width: u32, height: u32, warp_bytes: u64) -> Result<(), GpuFail> {
    let Some(bytes) = image_bytes(width, height) else {
        return Err(GpuFail::soft(format!(
            "{width}x{height} exceeds GPU buffer limits"
        )));
    };
    let limits = &ctx.limits;
    let max_binding = limits.max_storage_buffer_binding_size;
    if bytes == 0
        || bytes > max_binding
        || bytes > limits.max_buffer_size
        || warp_bytes > max_binding
        || warp_bytes > limits.max_buffer_size
    {
        return Err(GpuFail::soft(format!(
            "{width}x{height} exceeds GPU buffer limits ({max_binding} bytes per binding)"
        )));
    }
    let max_groups = u64::from(limits.max_compute_workgroups_per_dimension);
    let groups_x = u64::from(width).div_ceil(u64::from(WG));
    let groups_y = u64::from(height).div_ceil(u64::from(WG));
    if groups_x == 0 || groups_y == 0 || groups_x > max_groups || groups_y > max_groups {
        return Err(GpuFail::soft(format!(
            "{width}x{height} exceeds GPU dispatch limits"
        )));
    }
    Ok(())
}

fn render_gpu(
    ctx: &GpuContext,
    req: &NoiseRenderRequest<'_>,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, GpuFail> {
    let warp_bytes = req
        .warp
        .map(|warp| image_bytes(warp.width, warp.height).unwrap_or(u64::MAX))
        .unwrap_or(0);
    check_size(ctx, req.width, req.height, warp_bytes)?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let _job = ctx.job.lock().unwrap_or_else(|poison| poison.into_inner());
    if !ctx.usable() {
        return Err(GpuFail::fatal("GPU marked unusable"));
    }
    let oom_scope = ctx.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation_scope = ctx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = encode_and_run(ctx, req, cancel);
    let validation = pollster::block_on(validation_scope.pop());
    let oom = pollster::block_on(oom_scope.pop());
    if let Some(err) = validation {
        return Err(GpuFail::fatal(format!("GPU validation error: {err}")));
    }
    if let Some(err) = oom {
        return Err(GpuFail::soft(format!("GPU out of memory: {err}")));
    }
    if !ctx.usable() {
        return Err(GpuFail::fatal("GPU device lost or reported an error"));
    }
    result
}

fn upload(device: &wgpu::Device, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    let mut padded = bytes.to_vec();
    padded.resize(storage_size(bytes.len() as u64) as usize, 0);
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: &padded,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    })
}

fn encode_and_run(
    ctx: &GpuContext,
    req: &NoiseRenderRequest<'_>,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, GpuFail> {
    let settings = req.settings.sanitized();
    let words = pack_params(req, &settings);
    let Some(byte_len) = image_bytes(req.width, req.height) else {
        return Err(GpuFail::soft("image size overflow"));
    };
    let len = usize::try_from(byte_len).map_err(|_| GpuFail::soft("image size overflow"))?;
    let warp_bytes: &[u8] = if let Some(warp) = req.warp {
        let need = (warp.width as usize)
            .saturating_mul(warp.height as usize)
            .saturating_mul(4);
        warp.rgba.get(..need).unwrap_or(&[])
    } else {
        &[]
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let uniform = ctx
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("noise params"),
            contents: bytemuck::cast_slice(&words),
            usage: wgpu::BufferUsages::UNIFORM,
        });
    let warp_buf = upload(&ctx.device, "noise warp", warp_bytes);
    let out = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("noise out"),
        size: storage_size(byte_len),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let encoder = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("duckx-noise"),
        });
    let mut encoder = encoder;
    let layout = ctx.pipeline.get_bind_group_layout(0);
    let group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("duckx-noise"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: warp_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: out.as_entire_binding(),
            },
        ],
    });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("duckx-noise"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&ctx.pipeline);
        pass.set_bind_group(0, &group, &[]);
        let groups_x = req.width.div_ceil(WG);
        let groups_y = req.height.div_ceil(WG);
        pass.dispatch_workgroups(groups_x, groups_y, 1);
    }
    let map_len = byte_len.next_multiple_of(wgpu::MAP_ALIGNMENT);
    let staging = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("noise readback"),
        size: map_len.max(storage_size(byte_len)),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(&out, 0, &staging, 0, byte_len);
    ctx.queue.submit([encoder.finish()]);
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    read_back(ctx, &staging, len).map(Some)
}

fn read_back(ctx: &GpuContext, staging: &wgpu::Buffer, len: usize) -> Result<Vec<u8>, GpuFail> {
    let map_len = (len as u64).next_multiple_of(wgpu::MAP_ALIGNMENT);
    let (tx, rx) = mpsc::channel();
    let slice = staging.slice(..map_len);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    ctx.device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(GPU_TIMEOUT),
        })
        .map_err(|err| GpuFail::fatal(format!("GPU wait failed: {err}")))?;
    match rx.recv_timeout(Duration::from_secs(1)) {
        Ok(Ok(())) => {}
        Ok(Err(err)) => return Err(GpuFail::soft(format!("GPU readback failed: {err}"))),
        Err(_) => return Err(GpuFail::fatal("GPU readback timed out")),
    }
    let bytes = match slice.get_mapped_range() {
        Ok(view) => view[..len].to_vec(),
        Err(err) => {
            staging.unmap();
            return Err(GpuFail::soft(format!("GPU readback mapping failed: {err}")));
        }
    };
    staging.unmap();
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::shader_source;
    use crate::{
        AutoBackend, CpuBackend, DistanceMetric, ExternalWarp, FractalMode, NoiseBackend,
        NoiseColorMode, NoiseDimension, NoiseError, NoiseKind, NoiseRenderRequest, NoiseSettings,
        WorleyFeature,
    };

    fn validated(src: &str) -> (naga::Module, naga::valid::ModuleInfo) {
        let module = naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|err| panic!("WGSL parse error:\n{}", err.emit_to_string(src)));
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .unwrap_or_else(|err| panic!("WGSL validation error:\n{}", err.emit_to_string(src)));
        (module, info)
    }

    #[test]
    fn shaders_parse_validate_and_translate() {
        let src = shader_source();
        for marker in [
            "duckx-noise-shader common",
            "duckx-noise-shader basis",
            "duckx-noise-shader patterns",
            "duckx-noise-shader main",
        ] {
            assert!(src.contains(marker), "missing {marker}");
        }
        let (module, info) = validated(&src);
        let entry = module
            .entry_points
            .iter()
            .find(|ep| ep.name == "main")
            .expect("main entry point");
        assert_eq!(entry.stage, naga::ShaderStage::Compute);
        assert_eq!(module.entry_points.len(), 1);

        let spirv_val = std::process::Command::new("spirv-val")
            .arg("--version")
            .output()
            .is_ok();
        let dxc = std::process::Command::new("dxc")
            .arg("--version")
            .output()
            .is_ok();
        let dir = std::env::temp_dir().join(format!("duckx-noise-shaders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");

        let spv = naga::back::spv::write_vec(
            &module,
            &info,
            &naga::back::spv::Options::default(),
            Some(&naga::back::spv::PipelineOptions {
                shader_stage: naga::ShaderStage::Compute,
                entry_point: "main".to_string(),
            }),
        )
        .expect("SPIR-V");
        if spirv_val {
            let path = dir.join("noise.spv");
            let bytes: Vec<u8> = spv.iter().flat_map(|word| word.to_le_bytes()).collect();
            std::fs::write(&path, bytes).expect("write spv");
            let out = std::process::Command::new("spirv-val")
                .args(["--target-env", "vulkan1.1"])
                .arg(&path)
                .output()
                .expect("run spirv-val");
            assert!(
                out.status.success(),
                "spirv-val failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        for model in [
            naga::back::hlsl::ShaderModel::V5_1,
            naga::back::hlsl::ShaderModel::V6_0,
        ] {
            let options = naga::back::hlsl::Options {
                shader_model: model,
                ..Default::default()
            };
            let pipeline = naga::back::hlsl::PipelineOptions {
                entry_point: Some((naga::ShaderStage::Compute, "main".to_string())),
                ..Default::default()
            };
            let mut hlsl = String::new();
            let reflection = naga::back::hlsl::Writer::new(&mut hlsl, &options, &pipeline)
                .write(&module, &info, None)
                .unwrap_or_else(|err| panic!("HLSL {model:?} failed: {err}"));
            let entry_name = match reflection.entry_point_names.first() {
                Some(Ok(name)) => name.clone(),
                other => panic!("HLSL entry point name: {other:?}"),
            };
            if dxc && model == naga::back::hlsl::ShaderModel::V6_0 {
                let path = dir.join("noise.hlsl");
                std::fs::write(&path, &hlsl).expect("write hlsl");
                let out = std::process::Command::new("dxc")
                    .args(["-T", "cs_6_0", "-E", &entry_name, "-HV", "2018"])
                    .arg(&path)
                    .output()
                    .expect("run dxc");
                assert!(
                    out.status.success(),
                    "dxc failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }

        naga::back::msl::write_string(
            &module,
            &info,
            &naga::back::msl::Options::default(),
            &naga::back::msl::PipelineOptions {
                entry_point: Some((naga::ShaderStage::Compute, "main".to_string())),
                ..Default::default()
            },
        )
        .expect("MSL");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn note_parity(text: &str) {
        eprintln!("{text}");
        if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
            let path = std::path::PathBuf::from(dir).join("noise-gpu-parity.txt");
            let _ = std::fs::write(path, text);
        }
    }

    fn sample_request() -> NoiseRenderRequest<'static> {
        NoiseRenderRequest {
            width: 8,
            height: 8,
            settings: NoiseSettings::default(),
            warp: None,
        }
    }

    #[test]
    fn auto_backend_rejects_empty_image() {
        let req = NoiseRenderRequest {
            width: 0,
            height: 4,
            settings: NoiseSettings::default(),
            warp: None,
        };
        let err = AutoBackend
            .render_rgba8(&req, &AtomicBool::new(false))
            .expect_err("zero width");
        assert!(matches!(
            err,
            NoiseError::InvalidDimensions {
                width: 0,
                height: 4
            }
        ));
    }

    #[test]
    fn auto_backend_cancel_returns_none() {
        let req = sample_request();
        let out = AutoBackend
            .render_rgba8(&req, &AtomicBool::new(true))
            .expect("cancel is not an error");
        assert!(out.is_none());
    }

    #[test]
    fn off_env_matches_cpu_and_records_fallback() {
        if std::env::var("DUCKX_NOISE_OFF_CHILD").is_err() {
            let exe = std::env::current_exe().expect("test exe");
            let output = std::process::Command::new(exe)
                .args([
                    "--exact",
                    "gpu::tests::off_env_matches_cpu_and_records_fallback",
                ])
                .env("DUCKX_NOISE_GPU", "off")
                .env("DUCKX_NOISE_OFF_CHILD", "1")
                .output()
                .expect("spawn child");
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success()
                    && stdout.contains("off_env_matches_cpu_and_records_fallback ... ok"),
                "status {}\nstdout:\n{stdout}\nstderr:\n{stderr}",
                output.status
            );
            return;
        }
        let req = sample_request();
        let cancel = AtomicBool::new(false);
        let cpu = CpuBackend
            .render_rgba8(&req, &cancel)
            .expect("cpu")
            .expect("image");
        let auto = AutoBackend
            .render_rgba8(&req, &cancel)
            .expect("auto")
            .expect("image");
        assert_eq!(auto, cpu);
        let reason = crate::last_gpu_fallback().expect("fallback recorded");
        assert!(
            reason.contains("DUCKX_NOISE_GPU=off"),
            "fallback was {reason}"
        );
    }

    struct Case {
        label: String,
        settings: NoiseSettings,
        external: bool,
    }

    fn colors() -> [(NoiseColorMode, bool); 4] {
        [
            (NoiseColorMode::Grayscale, false),
            (
                NoiseColorMode::ColorRamp {
                    color_a: [12, 40, 80, 20],
                    color_b: [240, 180, 30, 255],
                },
                true,
            ),
            (NoiseColorMode::CellColor, false),
            (NoiseColorMode::Rgb, false),
        ]
    }

    fn dims() -> [(NoiseDimension, &'static str); 2] {
        [
            (NoiseDimension::D2, "d2"),
            (NoiseDimension::D3 { z: 0.37 }, "d3"),
        ]
    }

    fn paint(settings: NoiseSettings, external: bool, label: String) -> Case {
        Case {
            label,
            settings,
            external,
        }
    }

    fn field_settings(
        kind: NoiseKind,
        fractal: FractalMode,
        dimension: NoiseDimension,
        tileable: bool,
        color: NoiseColorMode,
        invert: bool,
        warp_strength: f32,
    ) -> NoiseSettings {
        NoiseSettings {
            dimension,
            kind,
            fractal,
            seed: 11,
            scale: 6.0,
            tileable,
            octaves: 4,
            lacunarity: 2.0,
            persistence: 0.5,
            jitter: 0.85,
            warp_strength,
            warp_scale: 3.0,
            contrast: 1.15,
            brightness: 0.05,
            invert,
            color_mode: color,
            ..NoiseSettings::default()
        }
    }

    fn parity_cases() -> Vec<Case> {
        let kinds = [
            NoiseKind::Value,
            NoiseKind::Perlin,
            NoiseKind::Simplex,
            NoiseKind::Worley,
            NoiseKind::Clouds,
            NoiseKind::Marble,
            NoiseKind::Wood,
            NoiseKind::Grunge,
            NoiseKind::White,
            NoiseKind::Gaussian,
            NoiseKind::FilmGrain,
        ];
        let modes = [
            FractalMode::Single,
            FractalMode::Fbm,
            FractalMode::Ridged,
            FractalMode::Billow,
            FractalMode::Turbulence,
        ];
        let mut cases = Vec::new();
        for kind in kinds {
            for (dimension, dim_name) in dims() {
                for tileable in [false, true] {
                    for fractal in modes {
                        for (color, invert) in colors() {
                            let settings = field_settings(
                                kind, fractal, dimension, tileable, color, invert, 0.0,
                            );
                            cases.push(paint(
                                settings,
                                false,
                                format!("{kind:?} {fractal:?} {dim_name} tile={tileable} {color:?} invert={invert}"),
                            ));
                        }
                        let settings = field_settings(
                            kind,
                            fractal,
                            dimension,
                            tileable,
                            NoiseColorMode::Grayscale,
                            false,
                            0.35,
                        );
                        cases.push(paint(
                            settings,
                            false,
                            format!("{kind:?} {fractal:?} {dim_name} tile={tileable} self-warp"),
                        ));
                    }
                }
            }
        }
        for tileable in [false, true] {
            let settings = field_settings(
                NoiseKind::Perlin,
                FractalMode::Fbm,
                NoiseDimension::D2,
                tileable,
                NoiseColorMode::Grayscale,
                false,
                0.35,
            );
            cases.push(paint(
                settings,
                true,
                format!("external+self tile={tileable}"),
            ));
        }
        let features = [
            WorleyFeature::F1,
            WorleyFeature::F2,
            WorleyFeature::F2MinusF1,
            WorleyFeature::SmoothF1,
            WorleyFeature::CellId,
        ];
        let metrics = [
            DistanceMetric::Euclidean,
            DistanceMetric::Manhattan,
            DistanceMetric::Chebyshev,
        ];
        for feature in features {
            for metric in metrics {
                for (dimension, dim_name) in dims() {
                    let mut settings = field_settings(
                        NoiseKind::Worley,
                        FractalMode::Single,
                        dimension,
                        false,
                        NoiseColorMode::Grayscale,
                        false,
                        0.0,
                    );
                    settings.worley_feature = feature;
                    settings.metric = metric;
                    if feature == WorleyFeature::F1 && metric == DistanceMetric::Euclidean {
                        settings.jitter = 0.0;
                    }
                    cases.push(paint(
                        settings,
                        false,
                        format!("worley {feature:?} {metric:?} {dim_name}"),
                    ));
                }
            }
        }
        cases
    }

    fn warp_rgba() -> Vec<u8> {
        let mut rgba = vec![128_u8; 16 * 16 * 4];
        for y in 0..16 {
            for x in 0..16 {
                let i = (y * 16 + x) * 4;
                rgba[i] = if (x + y) % 5 == 0 {
                    128
                } else {
                    (x * 16) as u8
                };
                rgba[i + 1] = if x == 0 {
                    128
                } else {
                    255_u8.wrapping_sub((y as u8) * 8)
                };
                rgba[i + 2] = 128;
                rgba[i + 3] = if (x + y) % 7 == 0 { 128 } else { 255 };
            }
        }
        rgba
    }

    #[track_caller]
    fn compare(cpu: &[u8], gpu: &[u8], label: &str, max_delta: &mut u8, worst_label: &mut String) {
        assert_eq!(cpu.len(), gpu.len(), "{label}");
        let mut worst = 0_u8;
        let mut worst_i = 0_usize;
        for (i, (cpu_byte, gpu_byte)) in cpu.iter().zip(gpu.iter()).enumerate() {
            let delta = cpu_byte.abs_diff(*gpu_byte);
            if delta > worst {
                worst = delta;
                worst_i = i;
            }
        }
        if worst > *max_delta {
            *max_delta = worst;
            *worst_label = format!("{label} byte {worst_i}");
        }
        assert!(
            worst <= 2,
            "{label} max delta {worst} at byte {worst_i} cpu {} gpu {}",
            cpu[worst_i],
            gpu[worst_i]
        );
    }

    #[test]
    fn gpu_matches_cpu_or_falls_back() {
        let cancel = AtomicBool::new(false);
        let probe = sample_request();
        if crate::gpu_adapter().is_none() {
            let reason =
                crate::last_gpu_fallback().unwrap_or_else(|| "no suitable GPU adapter".to_string());
            let cpu = CpuBackend
                .render_rgba8(&probe, &cancel)
                .expect("cpu")
                .expect("image");
            let auto = AutoBackend
                .render_rgba8(&probe, &cancel)
                .expect("auto")
                .expect("image");
            assert_eq!(auto, cpu);
            note_parity(&format!("GPU parity skipped: {reason}"));
            return;
        }
        let warp_img = warp_rgba();
        let mut max_delta = 0_u8;
        let mut worst_label = String::new();
        for case in parity_cases() {
            let warp = case.external.then_some(ExternalWarp {
                width: 16,
                height: 16,
                rgba: warp_img.as_slice(),
                strength: 0.45,
            });
            let req = NoiseRenderRequest {
                width: 32,
                height: 32,
                settings: case.settings,
                warp,
            };
            let cpu = CpuBackend
                .render_rgba8(&req, &cancel)
                .unwrap_or_else(|err| panic!("{} cpu error: {err}", case.label))
                .unwrap_or_else(|| panic!("{} cpu cancelled", case.label));
            let gpu = crate::GpuBackend::new()
                .render_gpu_only(&req, &cancel)
                .unwrap_or_else(|err| panic!("{} request error: {err}", case.label));
            match gpu {
                Ok(Some(bytes)) => {
                    compare(&cpu, &bytes, &case.label, &mut max_delta, &mut worst_label);
                }
                Ok(None) => panic!("{} gpu cancelled", case.label),
                Err(reason) => panic!("{} gpu failed: {reason}", case.label),
            }
        }
        let non_square_cases = [
            (
                48_u32,
                24_u32,
                "48x24 non-tileable",
                field_settings(
                    NoiseKind::Perlin,
                    FractalMode::Fbm,
                    NoiseDimension::D2,
                    false,
                    NoiseColorMode::Grayscale,
                    false,
                    0.0,
                ),
                false,
            ),
            (
                48,
                24,
                "48x24 tileable",
                field_settings(
                    NoiseKind::Perlin,
                    FractalMode::Fbm,
                    NoiseDimension::D2,
                    true,
                    NoiseColorMode::Grayscale,
                    false,
                    0.0,
                ),
                false,
            ),
            (
                48,
                24,
                "48x24 external warp",
                field_settings(
                    NoiseKind::Perlin,
                    FractalMode::Fbm,
                    NoiseDimension::D2,
                    false,
                    NoiseColorMode::Grayscale,
                    false,
                    0.0,
                ),
                true,
            ),
            (
                24,
                48,
                "24x48 white rgb",
                field_settings(
                    NoiseKind::White,
                    FractalMode::Single,
                    NoiseDimension::D2,
                    false,
                    NoiseColorMode::Rgb,
                    false,
                    0.0,
                ),
                false,
            ),
            (
                24,
                48,
                "24x48 film grain",
                field_settings(
                    NoiseKind::FilmGrain,
                    FractalMode::Fbm,
                    NoiseDimension::D2,
                    true,
                    NoiseColorMode::Grayscale,
                    false,
                    0.0,
                ),
                false,
            ),
        ];
        for (width, height, label, settings, external) in non_square_cases {
            let warp = external.then_some(ExternalWarp {
                width: 16,
                height: 16,
                rgba: warp_img.as_slice(),
                strength: 0.45,
            });
            let req = NoiseRenderRequest {
                width,
                height,
                settings,
                warp,
            };
            let cpu = CpuBackend
                .render_rgba8(&req, &cancel)
                .unwrap_or_else(|err| panic!("{label} cpu error: {err}"))
                .unwrap_or_else(|| panic!("{label} cpu cancelled"));
            let gpu = crate::GpuBackend::new()
                .render_gpu_only(&req, &cancel)
                .unwrap_or_else(|err| panic!("{label} request error: {err}"));
            match gpu {
                Ok(Some(bytes)) => {
                    compare(&cpu, &bytes, label, &mut max_delta, &mut worst_label);
                }
                Ok(None) => panic!("{label} gpu cancelled"),
                Err(reason) => panic!("{label} gpu failed: {reason}"),
            }
        }
        note_parity(&format!(
            "gpu parity max channel delta {max_delta} at {worst_label}"
        ));
    }
}
