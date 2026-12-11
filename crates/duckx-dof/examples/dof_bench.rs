//! Rough timing of the engine on synthetic scenes.
//!
//! `cargo run --release -p duckx-dof --example dof_bench -- 2048 2048`
//! times the CPU engine; add `gpu` as a third argument to time the GPU
//! backend instead (`DUCKX_DOF_GPU=software` also allows software adapters).

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use duckx_dof::{CpuBackend, DofBackend, DofImage, DofSettings, Quality};

fn main() {
    let mut args = std::env::args().skip(1);
    let w: usize = args.next().and_then(|v| v.parse().ok()).unwrap_or(2048);
    let h: usize = args.next().and_then(|v| v.parse().ok()).unwrap_or(2048);
    let use_gpu = args.next().is_some_and(|v| v == "gpu");
    let backend: Box<dyn DofBackend> = if use_gpu {
        gpu_backend()
    } else {
        Box::new(CpuBackend)
    };
    let mut rgba = vec![0u8; w * h * 4];
    let mut depth = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let checker = ((x / 32) + (y / 32)) % 2 == 0;
            let v = if checker { 230 } else { 40 };
            rgba[i..i + 4].copy_from_slice(&[v, (x * 255 / w) as u8, (y * 255 / h) as u8, 255]);
            // Ground-plane style ramp plus a near box in the middle.
            let mut d = (y * 255 / h) as u8;
            if x > w / 3 && x < w / 2 && y > h / 3 && y < h / 2 {
                d = 20;
            }
            depth[i..i + 4].copy_from_slice(&[d, d, d, 255]);
        }
    }
    let image = DofImage {
        width: w as u32,
        height: h as u32,
        rgba: &rgba,
    };
    let depth_image = DofImage {
        width: w as u32,
        height: h as u32,
        rgba: &depth,
    };
    let cancel = AtomicBool::new(false);
    let cases: [(&str, bool, f32, Option<f32>, Quality); 5] = [
        ("depth size 16", true, 16.0, None, Quality::High),
        (
            "depth size 64 max 128",
            true,
            64.0,
            Some(128.0),
            Quality::High,
        ),
        (
            "depth size 64 preview",
            true,
            64.0,
            Some(128.0),
            Quality::Preview,
        ),
        ("2d size 16", false, 16.0, None, Quality::High),
        ("2d size 128", false, 128.0, None, Quality::High),
    ];
    for (name, use_depth, size, max_size, quality) in cases {
        let settings = DofSettings {
            focus: 0.5,
            size,
            max_size,
            quality,
            ..DofSettings::default()
        };
        let start = Instant::now();
        let out = backend.render(
            &image,
            use_depth.then_some(&depth_image),
            &settings,
            &cancel,
        );
        let elapsed = start.elapsed();
        let ok = matches!(out, Ok(Some(ref v)) if v.len() == w * h * 4);
        println!("{w}x{h} {name}: {elapsed:?} ok={ok}");
    }
}

#[cfg(feature = "gpu")]
fn gpu_backend() -> Box<dyn DofBackend> {
    match duckx_dof::gpu_adapter() {
        Some(info) => println!("GPU: {info}"),
        None => println!("no hardware GPU; set DUCKX_DOF_GPU=software or expect CPU fallback"),
    }
    // Warm up: device, pipelines and driver shader compilation.
    let tiny = [0_u8; 16];
    let image = DofImage {
        width: 2,
        height: 2,
        rgba: &tiny,
    };
    let _ = duckx_dof::GpuBackend::new().render(
        &image,
        None,
        &DofSettings::default(),
        &AtomicBool::new(false),
    );
    if let Some(reason) = duckx_dof::last_gpu_fallback() {
        println!("last GPU fallback: {reason}");
    }
    Box::new(duckx_dof::GpuBackend::new())
}

#[cfg(not(feature = "gpu"))]
fn gpu_backend() -> Box<dyn DofBackend> {
    println!("built without the gpu feature; timing the CPU");
    Box::new(CpuBackend)
}
