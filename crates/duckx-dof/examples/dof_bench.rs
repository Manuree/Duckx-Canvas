//! Rough timing of the CPU engine on synthetic scenes.
//!
//! `cargo run --release -p duckx-dof --example dof_bench -- 2048 2048`

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use duckx_dof::{DofImage, DofSettings, Quality};

fn main() {
    let mut args = std::env::args().skip(1);
    let w: usize = args.next().and_then(|v| v.parse().ok()).unwrap_or(2048);
    let h: usize = args.next().and_then(|v| v.parse().ok()).unwrap_or(2048);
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
        let out = duckx_dof::render(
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
