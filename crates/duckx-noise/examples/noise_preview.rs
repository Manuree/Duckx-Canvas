//! Writes 256x256 binary PPM previews. No image crate.
//!
//! `cargo run -p duckx-noise --example noise_preview --release`

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use duckx_noise::{
    CpuBackend, FractalMode, NoiseBackend, NoiseKind, NoiseRenderRequest, NoiseSettings,
    WorleyFeature,
};

fn main() {
    let dir = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("duckx-noise-previews"));
    fs::create_dir_all(&dir).expect("preview dir");
    let shots = [
        ("perlin_fbm.ppm", shot(NoiseKind::Perlin, false, 7, 6.0, 5)),
        (
            "simplex_tileable.ppm",
            shot(NoiseKind::Simplex, true, 3, 6.0, 4),
        ),
        ("worley_f1.ppm", worley_shot()),
        ("clouds.ppm", shot(NoiseKind::Clouds, false, 21, 5.0, 6)),
        ("marble.ppm", shot(NoiseKind::Marble, false, 4, 6.0, 4)),
        ("wood.ppm", shot(NoiseKind::Wood, false, 9, 8.0, 4)),
        ("grunge.ppm", shot(NoiseKind::Grunge, false, 13, 5.0, 5)),
    ];
    for (name, settings) in shots {
        let rgba = render(&settings);
        let path = dir.join(name);
        write_ppm(&path, 256, 256, &rgba);
        println!("{}", path.display());
    }
}

fn shot(kind: NoiseKind, tileable: bool, seed: u32, scale: f32, octaves: u8) -> NoiseSettings {
    NoiseSettings {
        kind,
        fractal: FractalMode::Fbm,
        seed,
        scale,
        octaves,
        tileable,
        lacunarity: 2.0,
        persistence: 0.5,
        ..NoiseSettings::default()
    }
}

fn worley_shot() -> NoiseSettings {
    NoiseSettings {
        kind: NoiseKind::Worley,
        fractal: FractalMode::Single,
        worley_feature: WorleyFeature::F1,
        jitter: 0.9,
        seed: 11,
        scale: 8.0,
        octaves: 1,
        ..NoiseSettings::default()
    }
}

fn render(settings: &NoiseSettings) -> Vec<u8> {
    let req = NoiseRenderRequest {
        width: 256,
        height: 256,
        settings: *settings,
        warp: None,
    };
    CpuBackend
        .render_rgba8(&req, &AtomicBool::new(false))
        .expect("render")
        .expect("image")
}

fn write_ppm(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) {
    let mut file = fs::File::create(path).expect("ppm");
    write!(file, "P6\n{width} {height}\n255\n").expect("header");
    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for px in rgba.as_chunks::<4>().0 {
        rgb.extend_from_slice(&px[..3]);
    }
    file.write_all(&rgb).expect("pixels");
}
