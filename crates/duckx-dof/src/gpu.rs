//! wgpu compute backend.
//!
//! Mirrors the CPU engine pass for pass: the same layer schedule (computed
//! on the CPU, it is cheap), sRGB decode through the same table, per-layer
//! plane build, exact nearest-site fill, pyramid plus exact disc blur, and
//! back-to-front premultiplied compositing. All images live in flat storage
//! buffers, so there is no texture row pitch to get wrong on DX12 or Vulkan.
//!
//! The device and pipelines are created once per process. Anything that
//! goes wrong (no adapter, limits too small, out of memory, validation
//! error, device loss, a panic inside wgpu) makes [`GpuBackend`] fall back
//! to the CPU engine, so a render never fails because of the GPU.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rayon::prelude::*;
use wgpu::util::DeviceExt;

use crate::layers::{self, LayerJob, Rect, Schedule};
use crate::{
    Aperture, DofBackend, DofError, DofImage, DofSettings, Prepared, Quality, Work, color, disc,
};

/// Longest a single render may keep the GPU busy before it is abandoned.
const GPU_TIMEOUT: Duration = Duration::from_secs(60);

/// Largest horizontal pad the disc pass ever needs (working radius 16).
const MAX_PAD: usize = 20;

/// Workgroup edge for 2D passes and width for 1D passes (must match WGSL).
const WG_2D: u32 = 16;
const WG_1D: u32 = 64;
const PREFIX_TILE: usize = 256;

const SRC_COMMON: &str = include_str!("shaders/common.wgsl");
const SRC_SPLIT: &str = include_str!("shaders/split.wgsl");

/// One compute shader: file body, entry point, and whether it needs the
/// per-pixel split bindings.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ShaderDef {
    pub(crate) name: &'static str,
    pub(crate) entry: &'static str,
    pub(crate) split: bool,
    pub(crate) body: &'static str,
}

#[derive(Clone, Copy, Debug)]
enum Pass {
    Decode,
    Remaining,
    Plane,
    Mask,
    Dilate,
    EdtColumns,
    EdtRows,
    Fill,
    Downsample,
    Upsample,
    Prefix,
    Disc,
    Composite,
    Encode,
}

/// Every shader, in [`Pass`] order.
pub(crate) const SHADERS: [ShaderDef; 14] = [
    ShaderDef {
        name: "decode",
        entry: "decode",
        split: false,
        body: include_str!("shaders/decode.wgsl"),
    },
    ShaderDef {
        name: "remaining",
        entry: "remaining",
        split: true,
        body: include_str!("shaders/remaining.wgsl"),
    },
    ShaderDef {
        name: "plane",
        entry: "layer_plane",
        split: true,
        body: include_str!("shaders/plane.wgsl"),
    },
    ShaderDef {
        name: "mask",
        entry: "own_mask",
        split: false,
        body: include_str!("shaders/mask.wgsl"),
    },
    ShaderDef {
        name: "dilate",
        entry: "dilate",
        split: false,
        body: include_str!("shaders/dilate.wgsl"),
    },
    ShaderDef {
        name: "edt_col",
        entry: "edt_columns",
        split: false,
        body: include_str!("shaders/edt_col.wgsl"),
    },
    ShaderDef {
        name: "edt_row",
        entry: "edt_rows",
        split: false,
        body: include_str!("shaders/edt_row.wgsl"),
    },
    ShaderDef {
        name: "fill",
        entry: "fill",
        split: true,
        body: include_str!("shaders/fill.wgsl"),
    },
    ShaderDef {
        name: "downsample",
        entry: "downsample",
        split: false,
        body: include_str!("shaders/downsample.wgsl"),
    },
    ShaderDef {
        name: "upsample",
        entry: "upsample",
        split: false,
        body: include_str!("shaders/upsample.wgsl"),
    },
    ShaderDef {
        name: "prefix",
        entry: "prefix",
        split: false,
        body: include_str!("shaders/prefix.wgsl"),
    },
    ShaderDef {
        name: "disc",
        entry: "disc",
        split: false,
        body: include_str!("shaders/disc.wgsl"),
    },
    ShaderDef {
        name: "composite",
        entry: "composite",
        split: false,
        body: include_str!("shaders/composite.wgsl"),
    },
    ShaderDef {
        name: "encode",
        entry: "encode",
        split: false,
        body: include_str!("shaders/encode.wgsl"),
    },
];

/// Full WGSL source of one shader.
pub(crate) fn shader_source(def: &ShaderDef) -> String {
    let mut src = String::with_capacity(SRC_COMMON.len() + SRC_SPLIT.len() + def.body.len() + 2);
    src.push_str(SRC_COMMON);
    src.push('\n');
    if def.split {
        src.push_str(SRC_SPLIT);
        src.push('\n');
    }
    src.push_str(def.body);
    src
}

/// The 64-byte uniform block every pass reads (`Params` in common.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Params {
    a: [u32; 4],
    b: [u32; 4],
    c: [f32; 4],
    d: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<Params>() == 64);
const _: () = assert!(std::mem::align_of::<Params>() == 4);

impl Params {
    fn words(&self) -> [u32; 16] {
        let mut out = [0_u32; 16];
        out[0..4].copy_from_slice(&self.a);
        out[4..8].copy_from_slice(&self.b);
        for i in 0..4 {
            out[8 + i] = self.c[i].to_bits();
            out[12 + i] = self.d[i].to_bits();
        }
        out
    }
}

/// One disc strip as the WGSL `Slice` struct (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct GpuSlice {
    dy: i32,
    hi: i32,
    lo: i32,
    pad0: i32,
    t: f32,
    s: f32,
    pad1: f32,
    pad2: f32,
}

const _: () = assert!(std::mem::size_of::<GpuSlice>() == 32);

impl GpuSlice {
    fn words(&self) -> [u32; 8] {
        [
            self.dy as u32,
            self.hi as u32,
            self.lo as u32,
            self.pad0 as u32,
            self.t.to_bits(),
            self.s.to_bits(),
            self.pad1.to_bits(),
            self.pad2.to_bits(),
        ]
    }
}

/// Why a GPU render did not produce an image.
#[derive(Debug)]
pub(crate) struct GpuFail {
    pub(crate) reason: String,
    /// Disable the GPU for the rest of the process.
    pub(crate) fatal: bool,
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

/// Process-wide device, queue and pipelines.
pub(crate) struct GpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: Vec<wgpu::ComputePipeline>,
    limits: wgpu::Limits,
    info: String,
    broken: Arc<AtomicBool>,
    /// One render at a time keeps VRAM use bounded.
    job: Mutex<()>,
}

impl GpuContext {
    fn usable(&self) -> bool {
        !self.broken.load(Ordering::Relaxed)
    }

    fn pipeline(&self, pass: Pass) -> &wgpu::ComputePipeline {
        &self.pipelines[pass as usize]
    }
}

/// How the `DUCKX_DOF_GPU` environment variable restricts the backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnvMode {
    Default,
    Off,
    Software,
}

fn env_mode() -> EnvMode {
    static MODE: OnceLock<EnvMode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("DUCKX_DOF_GPU") {
        Ok(v) => match v.trim().to_ascii_lowercase().as_str() {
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
    log::warn!("duckx-dof: GPU depth of field fell back to CPU: {reason}");
    let mut slot = last_fallback_slot()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    *slot = Some(reason);
}

/// The last reason a GPU render fell back to the CPU, if any.
pub fn last_gpu_fallback() -> Option<String> {
    last_fallback_slot()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

/// The shared context; `None` when no suitable GPU exists or it broke.
pub(crate) fn context(allow_software: bool) -> Option<&'static GpuContext> {
    static HARDWARE: OnceLock<Option<GpuContext>> = OnceLock::new();
    static ANY: OnceLock<Option<GpuContext>> = OnceLock::new();
    let mode = env_mode();
    if mode == EnvMode::Off {
        return None;
    }
    let allow_software = allow_software || mode == EnvMode::Software;
    let cell = if allow_software { &ANY } else { &HARDWARE };
    let ctx = cell
        .get_or_init(
            || match catch_unwind(AssertUnwindSafe(|| create_context(allow_software))) {
                Ok(Ok(ctx)) => {
                    log::info!("duckx-dof: GPU depth of field on {}", ctx.info);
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

/// Name and API of the GPU used for depth of field, if any (hardware only
/// unless `DUCKX_DOF_GPU=software`).
pub fn gpu_adapter() -> Option<String> {
    context(false).map(|ctx| ctx.info.clone())
}

fn adapter_rank(info: &wgpu::AdapterInfo) -> (u8, u8) {
    let kind = match info.device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    };
    // Vulkan first: SPIR-V needs no extra shader compiler on Windows.
    let api = match info.backend {
        wgpu::Backend::Vulkan | wgpu::Backend::Metal => 0,
        wgpu::Backend::Dx12 => 1,
        _ => 2,
    };
    (kind, api)
}

fn limits_ok(limits: &wgpu::Limits) -> bool {
    limits.max_storage_buffers_per_shader_stage >= 8
        && limits.max_compute_workgroup_size_x >= PREFIX_TILE as u32
        && limits.max_compute_workgroup_size_y >= WG_2D
        && limits.max_compute_invocations_per_workgroup >= PREFIX_TILE as u32
        && limits.max_compute_workgroup_storage_size >= 16 * PREFIX_TILE as u32
        && limits.max_uniform_buffer_binding_size >= 64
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
        label: Some("duckx-dof"),
        required_features: wgpu::Features::empty(),
        required_limits: limits.clone(),
        default_queue: wgpu::QueueDescriptor { label: None },
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .map_err(|err| format!("{label}: device request failed: {err}"))?;

    let broken = Arc::new(AtomicBool::new(false));
    {
        let broken = broken.clone();
        device.on_uncaptured_error(Arc::new(move |err: wgpu::Error| {
            log::error!("duckx-dof: uncaptured GPU error: {err}");
            broken.store(true, Ordering::Relaxed);
        }));
    }
    {
        let broken = broken.clone();
        device.set_device_lost_callback(move |reason, message| {
            log::error!("duckx-dof: GPU device lost ({reason:?}): {message}");
            broken.store(true, Ordering::Relaxed);
        });
    }

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipelines: Vec<wgpu::ComputePipeline> = SHADERS
        .iter()
        .map(|def| {
            let source = shader_source(def);
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(def.name),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(def.name),
                layout: None,
                module: &module,
                entry_point: Some(def.entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        })
        .collect();
    if let Some(err) = pollster::block_on(scope.pop()) {
        return Err(format!("{label}: shader pipeline error: {err}"));
    }
    if broken.load(Ordering::Relaxed) {
        return Err(format!("{label}: device reported an error during setup"));
    }

    Ok(GpuContext {
        device,
        queue,
        pipelines,
        limits,
        info: label,
        broken,
        job: Mutex::new(()),
    })
}

/// GPU backend with automatic CPU fallback.
///
/// Uses a hardware GPU when one is available (Vulkan preferred, then DX12
/// or Metal). Software adapters are skipped unless requested, because they
/// are slower than the CPU engine. `DUCKX_DOF_GPU=off` forces the CPU and
/// `DUCKX_DOF_GPU=software` allows software adapters.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuBackend {
    allow_software: bool,
}

impl GpuBackend {
    /// Hardware GPU only, else CPU.
    pub fn new() -> Self {
        Self::default()
    }

    /// Also accepts software adapters (lavapipe, WARP). Mostly for tests.
    pub fn with_software_adapters() -> Self {
        Self {
            allow_software: true,
        }
    }

    /// Renders on the GPU only. `Err` explains why the GPU was not used;
    /// the CPU is never involved apart from the shared preparation.
    pub fn render_gpu_only(
        &self,
        image: &DofImage<'_>,
        depth: Option<&DofImage<'_>>,
        settings: &DofSettings,
        cancel: &AtomicBool,
    ) -> Result<Result<Option<Vec<u8>>, String>, DofError> {
        if cancel.load(Ordering::Relaxed) {
            return crate::render(image, depth, settings, cancel).map(Ok);
        }
        let work = match crate::prepare(image, depth, settings)? {
            Prepared::Done(out) => return Ok(Ok(Some(out))),
            Prepared::Work(work) => work,
        };
        let Some(ctx) = context(self.allow_software) else {
            return Ok(Err(
                last_gpu_fallback().unwrap_or_else(|| "GPU unavailable".to_string())
            ));
        };
        Ok(run_guarded(ctx, image, &work, cancel).map_err(|fail| fail.reason))
    }
}

fn run_guarded(
    ctx: &GpuContext,
    image: &DofImage<'_>,
    work: &Work,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, GpuFail> {
    let result = match catch_unwind(AssertUnwindSafe(|| render_gpu(ctx, image, work, cancel))) {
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

impl DofBackend for GpuBackend {
    fn render(
        &self,
        image: &DofImage<'_>,
        depth: Option<&DofImage<'_>>,
        settings: &DofSettings,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, DofError> {
        if cancel.load(Ordering::Relaxed) {
            return crate::render(image, depth, settings, cancel);
        }
        let work = match crate::prepare(image, depth, settings)? {
            Prepared::Done(out) => return Ok(Some(out)),
            Prepared::Work(work) => work,
        };
        if let Some(ctx) = context(self.allow_software)
            && let Ok(out) = run_guarded(ctx, image, &work, cancel)
        {
            return Ok(out);
        }
        Ok(crate::render_cpu(image, &work, cancel))
    }
}

/// Storage buffers for one render.
struct Buffers {
    col: wgpu::Buffer,
    rem: wgpu::Buffer,
    acc: wgpu::Buffer,
    small: wgpu::Buffer,
    small_blur: wgpu::Buffer,
    blur: wgpu::Buffer,
    pre: wgpu::Buffer,
    tot: wgpu::Buffer,
    layered: Option<LayerBuffers>,
}

/// Extra buffers for depth-layered renders.
struct LayerBuffers {
    ids: wgpu::Buffer,
    share: wgpu::Buffer,
    plane: wgpu::Buffer,
    mask_a: wgpu::Buffer,
    mask_b: wgpu::Buffer,
    col_row: wgpu::Buffer,
    env_v: wgpu::Buffer,
    env_z: wgpu::Buffer,
    nearest: wgpu::Buffer,
}

struct Gpu<'a> {
    ctx: &'a GpuContext,
    encoder: wgpu::CommandEncoder,
}

impl<'a> Gpu<'a> {
    fn new(ctx: &'a GpuContext) -> Self {
        let encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("duckx-dof"),
            });
        Self { ctx, encoder }
    }

    fn storage(&self, label: &str, bytes: u64) -> wgpu::Buffer {
        self.ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes.max(16).next_multiple_of(4),
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn upload(&self, label: &str, bytes: &[u8]) -> wgpu::Buffer {
        if bytes.len().is_multiple_of(4) && bytes.len() >= 16 {
            return self
                .ctx
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: bytes,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                });
        }
        let mut padded = bytes.to_vec();
        padded.resize(bytes.len().max(16).next_multiple_of(4), 0);
        self.ctx
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: &padded,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            })
    }

    /// Records one dispatch. `bindings` are (binding, buffer) after the
    /// uniform block at binding 0.
    fn dispatch(
        &mut self,
        pass: Pass,
        params: Params,
        bindings: &[(u32, &wgpu::Buffer)],
        groups: [u32; 2],
    ) {
        if groups[0] == 0 || groups[1] == 0 {
            return;
        }
        let words = params.words();
        let uniform = self
            .ctx
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("duckx-dof params"),
                contents: bytemuck::cast_slice(&words),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let pipeline = self.ctx.pipeline(pass);
        let layout = pipeline.get_bind_group_layout(0);
        let mut entries = Vec::with_capacity(bindings.len() + 1);
        entries.push(wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        });
        for (binding, buffer) in bindings {
            entries.push(wgpu::BindGroupEntry {
                binding: *binding,
                resource: buffer.as_entire_binding(),
            });
        }
        let group = self
            .ctx
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &layout,
                entries: &entries,
            });
        let mut compute = self
            .encoder
            .begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: None,
            });
        compute.set_pipeline(pipeline);
        compute.set_bind_group(0, &group, &[]);
        compute.dispatch_workgroups(groups[0], groups[1], 1);
    }

    /// Submits what was recorded so far and starts a new encoder.
    fn submit(&mut self) {
        let encoder = std::mem::replace(
            &mut self.encoder,
            self.ctx
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("duckx-dof"),
                }),
        );
        self.ctx.queue.submit([encoder.finish()]);
    }
}

fn groups_2d(w: usize, h: usize) -> [u32; 2] {
    [(w as u32).div_ceil(WG_2D), (h as u32).div_ceil(WG_2D)]
}

fn groups_1d(n: usize) -> [u32; 2] {
    [(n as u32).div_ceil(WG_1D), 1]
}

fn u(v: usize) -> u32 {
    v as u32
}

/// Steps of the separable dilation: 1, 2, 4, ... and a remainder, which
/// together reach exactly `radius`.
fn dilation_steps(radius: usize) -> Vec<u32> {
    let mut steps = Vec::new();
    let mut covered = 0_usize;
    let mut step = 1_usize;
    while covered + step <= radius {
        steps.push(u(step));
        covered += step;
        step *= 2;
    }
    if covered < radius {
        steps.push(u(radius - covered));
    }
    steps
}

fn check_size(ctx: &GpuContext, w: usize, h: usize) -> Result<(), GpuFail> {
    let limits = &ctx.limits;
    let n = (w as u64) * (h as u64);
    let biggest = ((w + 2 * MAX_PAD) as u64) * (h as u64) * 16;
    let max_binding = limits.max_storage_buffer_binding_size;
    if n == 0 || biggest > max_binding || biggest > limits.max_buffer_size {
        return Err(GpuFail::soft(format!(
            "{w}x{h} exceeds GPU buffer limits ({max_binding} bytes per binding)"
        )));
    }
    let max_groups = u64::from(limits.max_compute_workgroups_per_dimension);
    let wide = (w as u64)
        .div_ceil(u64::from(WG_2D))
        .max((w as u64).div_ceil(PREFIX_TILE as u64));
    if wide > max_groups
        || h as u64 > max_groups
        || (h as u64).div_ceil(u64::from(WG_1D)) > max_groups
    {
        return Err(GpuFail::soft(format!(
            "{w}x{h} exceeds GPU dispatch limits"
        )));
    }
    Ok(())
}

fn render_gpu(
    ctx: &GpuContext,
    image: &DofImage<'_>,
    work: &Work,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, GpuFail> {
    let w = image.width as usize;
    let h = image.height as usize;
    let n = w * h;
    check_size(ctx, w, h)?;
    let settings = &work.settings;

    // The layer plan is cheap and shared with the CPU engine.
    let schedule = match &work.coc {
        Some(coc) => {
            let alpha: Vec<f32> = image.rgba[..n * 4]
                .par_chunks(4)
                .map(|px| px[3] as f32 / 255.0)
                .collect();
            layers::schedule(&alpha, coc, w, h, settings)
        }
        None => None,
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let _job = ctx.job.lock().unwrap_or_else(|poison| poison.into_inner());
    if !ctx.usable() {
        return Err(GpuFail::fatal("GPU marked unusable"));
    }
    let oom_scope = ctx.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation_scope = ctx.device.push_error_scope(wgpu::ErrorFilter::Validation);

    let result = encode_and_run(
        ctx,
        image,
        settings,
        work.coc.is_some(),
        schedule.as_ref(),
        cancel,
    );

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

fn encode_and_run(
    ctx: &GpuContext,
    image: &DofImage<'_>,
    settings: &DofSettings,
    has_depth: bool,
    schedule: Option<&Schedule>,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, GpuFail> {
    let w = image.width as usize;
    let h = image.height as usize;
    let n = w * h;
    let n64 = n as u64;
    let mut gpu = Gpu::new(ctx);
    let lut = color::lut(settings.linear_light);

    let mut lut_values = [0.0_f32; 512];
    lut_values[..256].copy_from_slice(&lut.to_lin);
    for (i, slot) in lut_values[256..].iter_mut().enumerate() {
        *slot = i as f32 / 255.0;
    }
    let src = gpu.upload("dof src", &image.rgba[..n * 4]);
    let lut_buf = gpu.upload("dof lut", bytemuck::cast_slice(&lut_values));
    let table = gpu.upload("dof encode table", &lut.to_u8);

    let small_n = (w.div_ceil(2) * h.div_ceil(2)) as u64;
    let pre_w = (w + 2 * MAX_PAD) as u64;
    let tiles = (w + 2 * MAX_PAD).div_ceil(PREFIX_TILE) as u64;
    let layered = schedule.map(|plan| {
        let ids: Vec<u32> = plan
            .splits
            .par_iter()
            .map(|s| u32::from(s.first) | (u32::from(s.second) << 8))
            .collect();
        let share: Vec<f32> = plan.splits.par_iter().map(|s| s.share).collect();
        LayerBuffers {
            ids: gpu.upload("dof ids", bytemuck::cast_slice(&ids)),
            share: gpu.upload("dof share", bytemuck::cast_slice(&share)),
            plane: gpu.storage("dof plane", n64 * 16),
            mask_a: gpu.storage("dof mask a", n64 * 4),
            mask_b: gpu.storage("dof mask b", n64 * 4),
            col_row: gpu.storage("dof column rows", n64 * 4),
            env_v: gpu.storage("dof envelope v", n64 * 4),
            env_z: gpu.storage("dof envelope z", (w as u64 + 1) * h as u64 * 4),
            nearest: gpu.storage("dof nearest", n64 * 4),
        }
    });
    let bufs = Buffers {
        col: gpu.storage("dof colour", n64 * 16),
        rem: gpu.storage("dof remaining", n64 * 4),
        acc: gpu.storage("dof accumulator", n64 * 16),
        small: gpu.storage("dof small", small_n * 16),
        small_blur: gpu.storage("dof small blur", small_n * 16),
        blur: gpu.storage("dof blur", n64 * 16),
        pre: gpu.storage("dof prefix", pre_w * h as u64 * 16),
        tot: gpu.storage("dof tile totals", tiles * h as u64 * 16),
        layered,
    };

    let full = Params {
        a: [u(w), u(h), 0, 0],
        ..Params::default()
    };
    gpu.dispatch(
        Pass::Decode,
        full,
        &[(1, &src), (2, &lut_buf), (3, &bufs.col), (4, &bufs.rem)],
        groups_2d(w, h),
    );

    let result_buf: &wgpu::Buffer = if !has_depth {
        blur(
            &mut gpu,
            &bufs,
            &bufs.col,
            w,
            h,
            layers::uniform_radius(settings),
            settings.quality,
            settings.aperture,
        )
    } else if let (Some(plan), Some(lb)) = (schedule, bufs.layered.as_ref()) {
        for job in &plan.jobs {
            if cancel.load(Ordering::Relaxed) {
                gpu.submit();
                return Ok(None);
            }
            render_layer(
                &mut gpu,
                &bufs,
                lb,
                job,
                w,
                settings.quality,
                settings.aperture,
            );
            gpu.submit();
        }
        &bufs.acc
    } else {
        // No layer needs blur: decode and encode only, like the CPU.
        &bufs.col
    };

    let out = gpu.storage("dof out", n64 * 4);
    gpu.dispatch(
        Pass::Encode,
        full,
        &[(1, result_buf), (2, &table), (3, &out)],
        groups_2d(w, h),
    );
    let staging = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("dof readback"),
        size: (n64 * 4).max(16),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.encoder
        .copy_buffer_to_buffer(&out, 0, &staging, 0, n64 * 4);
    gpu.submit();

    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    read_back(ctx, &staging, n * 4).map(Some)
}

fn read_back(ctx: &GpuContext, staging: &wgpu::Buffer, len: usize) -> Result<Vec<u8>, GpuFail> {
    let (tx, rx) = mpsc::channel();
    let slice = staging.slice(..len as u64);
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
        Err(_) => return Err(GpuFail::fatal("GPU readback never completed")),
    }
    let bytes = {
        let view = slice
            .get_mapped_range()
            .map_err(|err| GpuFail::soft(format!("GPU readback mapping failed: {err}")))?;
        view.to_vec()
    };
    staging.unmap();
    Ok(bytes)
}

fn rect_params(w: usize, id: u8, rect: Rect) -> Params {
    Params {
        a: [u(w), u32::from(id), u(rect.width()), u(rect.height())],
        b: [u(rect.x0), u(rect.y0), 0, 0],
        ..Params::default()
    }
}

fn render_layer(
    gpu: &mut Gpu<'_>,
    bufs: &Buffers,
    lb: &LayerBuffers,
    job: &LayerJob,
    w: usize,
    quality: Quality,
    aperture: Aperture,
) {
    let LayerJob {
        id,
        radius,
        own,
        fill,
        work,
    } = *job;
    let (cw, ch) = (work.width(), work.height());

    gpu.dispatch(
        Pass::Remaining,
        rect_params(w, id, own),
        &[(1, &lb.ids), (2, &lb.share), (3, &bufs.col), (4, &bufs.rem)],
        groups_2d(own.width(), own.height()),
    );
    let work_params = rect_params(w, id, work);
    gpu.dispatch(
        Pass::Plane,
        work_params,
        &[(1, &lb.ids), (2, &lb.share), (3, &bufs.col), (4, &lb.plane)],
        groups_2d(cw, ch),
    );

    if let Some(distance) = fill {
        let crop = Params {
            a: [u(cw), u(ch), 0, 0],
            ..Params::default()
        };
        gpu.dispatch(
            Pass::Mask,
            crop,
            &[(1, &lb.plane), (2, &lb.mask_a)],
            groups_2d(cw, ch),
        );
        let mut region = &lb.mask_a;
        let mut spare = &lb.mask_b;
        for axis in 0..2_u32 {
            for step in dilation_steps(distance) {
                let params = Params {
                    a: [u(cw), u(ch), step, axis],
                    ..Params::default()
                };
                gpu.dispatch(
                    Pass::Dilate,
                    params,
                    &[(1, region), (2, spare)],
                    groups_2d(cw, ch),
                );
                std::mem::swap(&mut region, &mut spare);
            }
        }
        let columns = Params {
            a: [u(w), u(cw), u(ch), 0],
            b: [u(work.x0), u(work.y0), 0, 0],
            ..Params::default()
        };
        gpu.dispatch(
            Pass::EdtColumns,
            columns,
            &[(1, &bufs.col), (2, &bufs.rem), (3, &lb.col_row)],
            groups_1d(cw),
        );
        gpu.dispatch(
            Pass::EdtRows,
            crop,
            &[
                (1, &lb.col_row),
                (2, &lb.env_v),
                (3, &lb.env_z),
                (4, &lb.nearest),
            ],
            groups_1d(ch),
        );
        gpu.dispatch(
            Pass::Fill,
            work_params,
            &[
                (1, &lb.ids),
                (2, &lb.share),
                (3, &bufs.col),
                (4, &bufs.rem),
                (5, region),
                (6, &lb.nearest),
                (7, &lb.plane),
            ],
            groups_2d(cw, ch),
        );
    }

    let blurred = blur(gpu, bufs, &lb.plane, cw, ch, radius, quality, aperture);
    gpu.dispatch(
        Pass::Composite,
        work_params,
        &[(1, blurred), (2, &bufs.acc)],
        groups_2d(cw, ch),
    );
}

/// Disc blur with the pyramid for large radii; returns the buffer holding
/// the result (`src` itself when there is nothing to blur).
fn blur<'b>(
    gpu: &mut Gpu<'_>,
    bufs: &'b Buffers,
    src: &'b wgpu::Buffer,
    w: usize,
    h: usize,
    radius: f32,
    quality: Quality,
    aperture: Aperture,
) -> &'b wgpu::Buffer {
    if radius <= 0.0 || !radius.is_finite() || w == 0 || h == 0 {
        return src;
    }
    let f = layers::pyramid_factor(radius, quality);
    if f == 1 {
        return if disc_blur(gpu, bufs, src, &bufs.blur, w, h, radius, aperture) {
            &bufs.blur
        } else {
            src
        };
    }
    let (ow, oh) = (w.div_ceil(f), h.div_ceil(f));
    let sizes = Params {
        a: [u(w), u(h), u(ow), u(oh)],
        b: [u(f), 0, 0, 0],
        c: [f as f32, 0.0, 0.0, 0.0],
        ..Params::default()
    };
    gpu.dispatch(
        Pass::Downsample,
        sizes,
        &[(1, src), (2, &bufs.small)],
        groups_2d(ow, oh),
    );
    let small = if disc_blur(
        gpu,
        bufs,
        &bufs.small,
        &bufs.small_blur,
        ow,
        oh,
        radius / f as f32,
        aperture,
    ) {
        &bufs.small_blur
    } else {
        &bufs.small
    };
    let up = Params {
        a: [u(ow), u(oh), u(w), u(h)],
        c: [f as f32, 0.0, 0.0, 0.0],
        ..Params::default()
    };
    gpu.dispatch(
        Pass::Upsample,
        up,
        &[(1, small), (2, &bufs.blur)],
        groups_2d(w, h),
    );
    &bufs.blur
}

/// Exact aperture blur of `src` into `dst`. Returns false (and records nothing)
/// when the chord table is empty, so the caller keeps `src`.
fn disc_blur(
    gpu: &mut Gpu<'_>,
    bufs: &Buffers,
    src: &wgpu::Buffer,
    dst: &wgpu::Buffer,
    w: usize,
    h: usize,
    radius: f32,
    aperture: Aperture,
) -> bool {
    let (slices, sum) = disc::aperture_slices(radius, aperture);
    if slices.is_empty() || sum <= 0.0 {
        return false;
    }
    let n = (f64::from(radius) + 0.5).ceil() as usize;
    let pad = (n + 2).min(MAX_PAD);
    let padded = w + 2 * pad;
    let tiles = padded.div_ceil(PREFIX_TILE);
    let words: Vec<u32> = slices
        .iter()
        .flat_map(|s| {
            GpuSlice {
                dy: s.dy as i32,
                hi: s.hi as i32,
                lo: s.lo as i32,
                pad0: 0,
                t: s.t as f32,
                s: s.s as f32,
                pad1: 0.0,
                pad2: 0.0,
            }
            .words()
        })
        .collect();
    let slice_buf = gpu.upload("dof disc slices", bytemuck::cast_slice(&words));
    let params = Params {
        a: [u(w), u(h), u(pad), u(padded)],
        b: [u(tiles), u(slices.len()), 0, 0],
        c: [(1.0 / sum) as f32, 0.0, 0.0, 0.0],
        ..Params::default()
    };
    gpu.dispatch(
        Pass::Prefix,
        params,
        &[(1, src), (2, &bufs.pre), (3, &bufs.tot)],
        [u(tiles), u(h)],
    );
    gpu.dispatch(
        Pass::Disc,
        params,
        &[
            (1, src),
            (2, &bufs.pre),
            (3, &bufs.tot),
            (4, &slice_buf),
            (5, dst),
        ],
        groups_2d(w, h),
    );
    true
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::{GpuBackend, SHADERS, dilation_steps, shader_source};
    use crate::{Aperture, CpuBackend, DofBackend, DofImage, DofSettings, Quality};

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

    /// Every shader must parse, validate with all checks, expose its compute
    /// entry point, and translate to SPIR-V (Vulkan), HLSL (DX12, both
    /// shader model 5.1 for FXC and 6.0 for DXC) and MSL (Metal).
    #[test]
    fn every_shader_validates_and_translates() {
        let spirv_val = std::process::Command::new("spirv-val")
            .arg("--version")
            .output()
            .is_ok();
        let dxc = std::process::Command::new("dxc")
            .arg("--version")
            .output()
            .is_ok();
        let dir = std::env::temp_dir().join(format!("duckx-dof-shaders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        for def in &SHADERS {
            let src = shader_source(def);
            let (module, info) = validated(&src);
            let entry = module
                .entry_points
                .iter()
                .find(|ep| ep.name == def.entry)
                .unwrap_or_else(|| panic!("{}: missing entry point {}", def.name, def.entry));
            assert_eq!(entry.stage, naga::ShaderStage::Compute, "{}", def.name);
            assert_eq!(
                module.entry_points.len(),
                1,
                "{}: one entry point",
                def.name
            );

            let spv = naga::back::spv::write_vec(
                &module,
                &info,
                &naga::back::spv::Options::default(),
                Some(&naga::back::spv::PipelineOptions {
                    shader_stage: naga::ShaderStage::Compute,
                    entry_point: def.entry.to_string(),
                }),
            )
            .unwrap_or_else(|err| panic!("{}: SPIR-V output failed: {err}", def.name));
            if spirv_val {
                let path = dir.join(format!("{}.spv", def.name));
                let bytes: Vec<u8> = spv.iter().flat_map(|w| w.to_le_bytes()).collect();
                std::fs::write(&path, bytes).expect("write spv");
                let out = std::process::Command::new("spirv-val")
                    .args(["--target-env", "vulkan1.1"])
                    .arg(&path)
                    .output()
                    .expect("run spirv-val");
                assert!(
                    out.status.success(),
                    "{}: spirv-val failed: {}",
                    def.name,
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
                    entry_point: Some((naga::ShaderStage::Compute, def.entry.to_string())),
                    ..Default::default()
                };
                let mut hlsl = String::new();
                let reflection = naga::back::hlsl::Writer::new(&mut hlsl, &options, &pipeline)
                    .write(&module, &info, None)
                    .unwrap_or_else(|err| {
                        panic!("{}: HLSL {model:?} output failed: {err}", def.name)
                    });
                let entry = match reflection.entry_point_names.first() {
                    Some(Ok(name)) => name.clone(),
                    other => panic!("{}: HLSL entry point name: {other:?}", def.name),
                };
                // Compile the shader model 6 output with DXC when it is installed.
                if dxc && model == naga::back::hlsl::ShaderModel::V6_0 {
                    let path = dir.join(format!("{}.hlsl", def.name));
                    std::fs::write(&path, &hlsl).expect("write hlsl");
                    let out = std::process::Command::new("dxc")
                        .args(["-T", "cs_6_0", "-E", &entry, "-HV", "2018"])
                        .arg(&path)
                        .output()
                        .expect("run dxc");
                    assert!(
                        out.status.success(),
                        "{}: dxc failed: {}",
                        def.name,
                        String::from_utf8_lossy(&out.stderr)
                    );
                }
            }

            naga::back::msl::write_string(
                &module,
                &info,
                &naga::back::msl::Options::default(),
                &naga::back::msl::PipelineOptions {
                    entry_point: Some((naga::ShaderStage::Compute, def.entry.to_string())),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|err| panic!("{}: MSL output failed: {err}", def.name));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dilation_steps_reach_exactly_the_radius() {
        for radius in 0..300_usize {
            let steps = dilation_steps(radius);
            // Reachable offsets from composing {-s, 0, s} for every step.
            let mut reach = vec![false; 2 * radius + 1 + 600];
            let centre = radius + 300;
            reach[centre] = true;
            for s in &steps {
                let s = *s as usize;
                let prev = reach.clone();
                for (i, on) in prev.iter().enumerate() {
                    if *on {
                        reach[i - s] = true;
                        reach[i + s] = true;
                    }
                }
            }
            for (i, on) in reach.iter().enumerate() {
                let d = i.abs_diff(centre);
                assert_eq!(*on, d <= radius, "radius {radius} offset {d}");
            }
        }
    }

    /// Deterministic pseudo-random bytes.
    fn noise(seed: u32, len: usize) -> Vec<u8> {
        let mut x = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 24) as u8
            })
            .collect()
    }

    struct Scene {
        name: &'static str,
        w: u32,
        h: u32,
        rgba: Vec<u8>,
        depth: Option<(u32, u32, Vec<u8>)>,
        settings: DofSettings,
    }

    fn scenes() -> Vec<Scene> {
        let mut out = Vec::new();
        // Checker + square occluder + foreground bar, depth layered.
        let (w, h) = (96_u32, 72_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        let mut depth = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let on = ((x / 6) + (y / 6)) % 2 == 0;
                let (c, d) = if (60..70).contains(&x) {
                    ([30, 220, 40, 255], 13)
                } else if (20..50).contains(&x) && (25..50).contains(&y) {
                    ([240, 40, 30, 255], 128)
                } else if on {
                    ([250, 250, 250, 255], 255)
                } else {
                    ([10, 10, 60, 255], 230)
                };
                rgba[i..i + 4].copy_from_slice(&c);
                depth[i..i + 4].copy_from_slice(&[d, d, d, 255]);
            }
        }
        for (name, size, max, quality) in [
            ("layered small", 6.0, None, Quality::High),
            ("layered large", 40.0, Some(60.0), Quality::High),
            ("layered preview", 24.0, None, Quality::Preview),
        ] {
            out.push(Scene {
                name,
                w,
                h,
                rgba: rgba.clone(),
                depth: Some((w, h, depth.clone())),
                settings: DofSettings {
                    focus: 128.0 / 255.0,
                    size,
                    max_size: max,
                    quality,
                    ..DofSettings::default()
                },
            });
        }
        // Noise image with partial alpha and a smooth depth ramp; wider than
        // one prefix tile so tile seams are exercised.
        let (w, h) = (600_u32, 40_u32);
        let mut rgba = noise(7, (w * h * 4) as usize);
        for px in rgba.chunks_mut(4) {
            px[3] = px[3].max(40);
        }
        let mut depth = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let d = (x * 255 / (w - 1)) as u8;
                depth[i..i + 4].copy_from_slice(&[d, d, d, 255]);
            }
        }
        out.push(Scene {
            name: "ramp wide",
            w,
            h,
            rgba: rgba.clone(),
            depth: Some((w, h, depth)),
            settings: DofSettings {
                focus: 0.4,
                range: 0.1,
                size: 20.0,
                ..DofSettings::default()
            },
        });
        // Odd size with a smaller, transparent-edged depth map, direct light.
        let (w, h) = (37_u32, 23_u32);
        let rgba = noise(3, (w * h * 4) as usize);
        let mut depth = noise(5, 10 * 7 * 4);
        depth[3] = 0;
        out.push(Scene {
            name: "odd sizes",
            w,
            h,
            rgba,
            depth: Some((10, 7, depth)),
            settings: DofSettings {
                focus: 0.3,
                size: 9.0,
                linear_light: false,
                ..DofSettings::default()
            },
        });
        // Uniform blurs without depth: full resolution, pyramid, preview.
        let (w, h) = (300_u32, 90_u32);
        let rgba = noise(11, (w * h * 4) as usize);
        for (name, size, scale, quality) in [
            ("uniform r8", 8.0, 1.0, Quality::High),
            ("uniform r100", 100.0, 1.0, Quality::High),
            ("uniform preview", 30.0, 0.5, Quality::Preview),
        ] {
            out.push(Scene {
                name,
                w,
                h,
                rgba: rgba.clone(),
                depth: None,
                settings: DofSettings {
                    size,
                    scale,
                    quality,
                    ..DofSettings::default()
                },
            });
        }
        // Blade chords on the shared slice path, full resolution (radius under 16).
        let (w, h) = (40_u32, 32_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        let mut depth = vec![0_u8; rgba.len()];
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
        for px in depth.chunks_exact_mut(4) {
            px.copy_from_slice(&[210, 210, 210, 255]);
        }
        let i = ((16 * w + 20) * 4) as usize;
        rgba[i..i + 4].copy_from_slice(&[255, 240, 220, 255]);
        out.push(Scene {
            name: "blades",
            w,
            h,
            rgba,
            depth: Some((w, h, depth)),
            settings: DofSettings {
                focus: 0.25,
                size: 9.0,
                aperture: Aperture::Blades {
                    count: 5,
                    rotation_deg: 18.0,
                    roundness: 0.2,
                },
                ..DofSettings::default()
            },
        });
        out
    }

    fn compare(name: &str, gpu: &[u8], cpu: &[u8]) -> (u8, f64) {
        assert_eq!(gpu.len(), cpu.len(), "{name}: length");
        let mut max = 0_u8;
        let mut sum = 0_u64;
        for (a, b) in gpu.iter().zip(cpu) {
            let d = a.abs_diff(*b);
            max = max.max(d);
            sum += u64::from(d);
        }
        (max, sum as f64 / gpu.len() as f64)
    }

    /// Runs the GPU backend for real when any adapter (including software
    /// ones such as lavapipe) exists, and compares it with the CPU engine.
    #[test]
    fn gpu_matches_cpu_when_an_adapter_exists() {
        let backend = GpuBackend::with_software_adapters();
        let cancel = AtomicBool::new(false);
        for scene in scenes() {
            let image = DofImage {
                width: scene.w,
                height: scene.h,
                rgba: &scene.rgba,
            };
            let depth = scene.depth.as_ref().map(|(w, h, d)| DofImage {
                width: *w,
                height: *h,
                rgba: d,
            });
            let cpu = CpuBackend
                .render(&image, depth.as_ref(), &scene.settings, &cancel)
                .expect("cpu")
                .expect("not cancelled");
            let gpu = match backend
                .render_gpu_only(&image, depth.as_ref(), &scene.settings, &cancel)
                .expect("valid input")
            {
                Ok(out) => out.expect("not cancelled"),
                Err(reason) => {
                    eprintln!("GPU parity test skipped: {reason}");
                    return;
                }
            };
            let (max, mean) = compare(scene.name, &gpu, &cpu);
            eprintln!("{}: max diff {max}, mean {mean:.4}", scene.name);
            assert!(max <= 3, "{}: max diff {max}", scene.name);
            assert!(mean < 0.05, "{}: mean diff {mean}", scene.name);
        }
    }

    /// The default backend always produces an image, through the GPU or
    /// the CPU fallback, and it is close to the CPU result.
    #[test]
    fn default_backend_always_renders() {
        let scene = scenes().remove(0);
        let image = DofImage {
            width: scene.w,
            height: scene.h,
            rgba: &scene.rgba,
        };
        let depth = scene.depth.as_ref().map(|(w, h, d)| DofImage {
            width: *w,
            height: *h,
            rgba: d,
        });
        let cancel = AtomicBool::new(false);
        let out = GpuBackend::new()
            .render(&image, depth.as_ref(), &scene.settings, &cancel)
            .expect("render")
            .expect("not cancelled");
        let cpu = CpuBackend
            .render(&image, depth.as_ref(), &scene.settings, &cancel)
            .expect("cpu")
            .expect("not cancelled");
        let (max, _) = compare("default", &out, &cpu);
        assert!(max <= 3, "max diff {max}");

        let cancelled = AtomicBool::new(true);
        let none = GpuBackend::new()
            .render(&image, depth.as_ref(), &scene.settings, &cancelled)
            .expect("render");
        assert!(none.is_none());
    }
}
