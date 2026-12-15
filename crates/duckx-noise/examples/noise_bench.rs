//! Times one release render of each basis and pattern at 512 and 2048.
//!
//! `cargo run -p duckx-noise --example noise_bench --release`

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use duckx_noise::{
    CpuBackend, FractalMode, NoiseBackend, NoiseKind, NoiseRenderRequest, NoiseSettings,
};

fn main() {
    let sizes = [512_u32, 2048];
    let kinds = [
        NoiseKind::Perlin,
        NoiseKind::Simplex,
        NoiseKind::Worley,
        NoiseKind::Clouds,
        NoiseKind::Marble,
        NoiseKind::Wood,
        NoiseKind::Grunge,
    ];
    let mut failed = false;
    for size in sizes {
        for kind in kinds {
            let settings = NoiseSettings {
                kind,
                fractal: FractalMode::Fbm,
                seed: 1,
                scale: 8.0,
                octaves: 4,
                lacunarity: 2.0,
                persistence: 0.5,
                tileable: false,
                ..NoiseSettings::default()
            };
            let req = NoiseRenderRequest {
                width: size,
                height: size,
                settings,
                warp: None,
            };
            let start = Instant::now();
            let out = CpuBackend.render_rgba8(&req, &AtomicBool::new(false));
            let elapsed = start.elapsed();
            let ok = match &out {
                Ok(Some(buf)) if buf.len() == (size as usize) * (size as usize) * 4 => {
                    let mut min_b = 255_u8;
                    let mut max_b = 0_u8;
                    let mut checksum = 0_u32;
                    for (i, b) in buf.iter().enumerate() {
                        checksum = checksum.wrapping_add(*b as u32);
                        if i % 4 == 0 {
                            min_b = min_b.min(*b);
                            max_b = max_b.max(*b);
                        }
                    }
                    let varied = max_b > min_b;
                    println!(
                        "{size}x{size} {kind:?} {elapsed:?} ok=true bytes={} r={min_b}..{max_b} checksum={checksum} varied={varied}",
                        buf.len()
                    );
                    varied
                }
                other => {
                    println!("{size}x{size} {kind:?} {elapsed:?} ok=false {other:?}");
                    false
                }
            };
            failed |= !ok;
        }
    }
    if failed {
        std::process::exit(1);
    }
}
