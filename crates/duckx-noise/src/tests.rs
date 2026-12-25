//! Behavior of the public eval and render API.

use std::sync::atomic::AtomicBool;

use super::{
    CpuBackend, DistanceMetric, ExternalWarp, FractalMode, NoiseBackend, NoiseColorMode,
    NoiseDimension, NoiseError, NoiseKind, NoiseRenderRequest, NoiseSettings, WorleyFeature,
};

const KINDS: [NoiseKind; 11] = [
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

const MODES: [FractalMode; 5] = [
    FractalMode::Single,
    FractalMode::Fbm,
    FractalMode::Ridged,
    FractalMode::Billow,
    FractalMode::Turbulence,
];

const BASES: [NoiseKind; 4] = [
    NoiseKind::Value,
    NoiseKind::Perlin,
    NoiseKind::Simplex,
    NoiseKind::Worley,
];

const PATTERNS: [NoiseKind; 5] = [
    NoiseKind::Clouds,
    NoiseKind::Marble,
    NoiseKind::Wood,
    NoiseKind::Grunge,
    NoiseKind::FilmGrain,
];

fn field(kind: NoiseKind, mode: FractalMode) -> NoiseSettings {
    NoiseSettings {
        kind,
        fractal: mode,
        seed: 11,
        scale: 6.0,
        octaves: 4,
        lacunarity: 2.0,
        persistence: 0.5,
        tileable: true,
        jitter: 0.85,
        ..NoiseSettings::default()
    }
}

fn at(settings: &NoiseSettings, x: f32, y: f32, z: f32, dim3: bool) -> f32 {
    if dim3 {
        super::eval_3d(x, y, z, settings)
    } else {
        super::eval_2d(x, y, settings)
    }
}

#[track_caller]
fn assert_unit(v: f32, label: &str) {
    assert!(
        v.is_finite() && (0.0..=1.0).contains(&v),
        "{label} value {v} is outside [0, 1]"
    );
}

#[test]
fn same_seed_is_bit_exact_and_other_seed_differs() {
    for kind in KINDS {
        let mut settings = field(kind, FractalMode::Fbm);
        settings.tileable = false;
        let a = super::eval_2d(0.2, 0.7, &settings);
        let b = super::eval_2d(0.2, 0.7, &settings);
        assert_eq!(a.to_bits(), b.to_bits(), "{kind:?} drifted");
        settings.seed = settings.seed.wrapping_add(1);
        let mut differed = false;
        for i in 0..8 {
            for j in 0..8 {
                let u = (i as f32 + 0.5) / 8.0;
                let v = (j as f32 + 0.5) / 8.0;
                let left = {
                    let mut s = field(kind, FractalMode::Fbm);
                    s.tileable = false;
                    s.seed = 11;
                    super::eval_2d(u, v, &s)
                };
                let right = super::eval_2d(u, v, &settings);
                if left.to_bits() != right.to_bits() {
                    differed = true;
                }
            }
        }
        assert!(differed, "{kind:?} ignored the seed");
    }
}

#[test]
fn range_is_finite_on_a_wide_grid() {
    let xs = [-4.0_f32, -0.7, 0.15, 0.9, 2.4];
    let ys = [-3.0_f32, -0.2, 0.4, 1.1, 3.5];
    let zs = [-1.5_f32, 0.3, 1.7];
    for kind in KINDS {
        for mode in MODES {
            let mut settings = field(kind, mode);
            settings.tileable = false;
            settings.scale = 5.5;
            settings.octaves = 3;
            for &x in &xs {
                for &y in &ys {
                    assert_unit(
                        super::eval_2d(x, y, &settings),
                        &format!("{kind:?}/{mode:?}/2d"),
                    );
                    for &z in &zs {
                        settings.dimension = NoiseDimension::D3 { z };
                        assert_unit(
                            super::eval_3d(x, y, z, &settings),
                            &format!("{kind:?}/{mode:?}/3d"),
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn kinds_are_not_flat() {
    for kind in KINDS {
        let settings = NoiseSettings {
            kind,
            seed: 5,
            scale: 6.0,
            octaves: 4,
            ..NoiseSettings::default()
        };
        let mut min_v = 1.0_f32;
        let mut max_v = 0.0_f32;
        for i in 0..16 {
            for j in 0..16 {
                let n = super::eval_2d(i as f32 / 16.0, j as f32 / 16.0, &settings);
                min_v = min_v.min(n);
                max_v = max_v.max(n);
            }
        }
        assert!(
            max_v - min_v > 0.15,
            "{kind:?} spread {} (min {min_v}, max {max_v})",
            max_v - min_v
        );
    }
}

#[test]
fn tileable_seams_hold_for_bases_fractals_patterns_and_warp() {
    let samples = [-0.4_f32, 0.0, 0.2, 0.55, 1.0, 1.35];
    for kind in BASES {
        for mode in MODES {
            let settings = field(kind, mode);
            assert_seams(&settings, &samples, &format!("{kind:?}/{mode:?}"));
        }
    }
    for kind in PATTERNS {
        for mode in MODES {
            let settings = field(kind, mode);
            assert_seams(&settings, &samples, &format!("{kind:?}/{mode:?}"));
        }
    }
    for kind in [NoiseKind::Perlin, NoiseKind::Simplex, NoiseKind::Worley] {
        let mut settings = field(kind, FractalMode::Fbm);
        settings.warp_strength = 0.18;
        settings.warp_scale = 3.0;
        settings.octaves = 3;
        assert_seams(&settings, &samples, &format!("warp {kind:?}"));
    }
    for kind in PATTERNS {
        let mut settings = field(kind, FractalMode::Fbm);
        settings.warp_strength = 0.12;
        settings.warp_scale = 3.0;
        settings.octaves = 3;
        assert_seams(&settings, &samples, &format!("warp {kind:?}"));
    }
}

#[test]
fn worley_metrics_tile() {
    let samples = [0.0_f32, 0.3, 0.8, 1.0];
    for metric in [
        DistanceMetric::Euclidean,
        DistanceMetric::Manhattan,
        DistanceMetric::Chebyshev,
    ] {
        let mut settings = field(NoiseKind::Worley, FractalMode::Fbm);
        settings.metric = metric;
        assert_seams(&settings, &samples, &format!("{metric:?}"));
    }
}

fn assert_seams(settings: &NoiseSettings, samples: &[f32], label: &str) {
    let eps = 1.0 / 64.0;
    for &dim3 in &[false, true] {
        for &t in samples {
            let z = 0.35;
            close(
                at(settings, 0.0, t, z, dim3),
                at(settings, 1.0, t, z, dim3),
                label,
            );
            close(
                at(settings, t, 0.0, z, dim3),
                at(settings, t, 1.0, z, dim3),
                label,
            );
            close(
                at(settings, 1.0 - eps, t, z, dim3),
                at(settings, -eps, t, z, dim3),
                label,
            );
            close(
                at(settings, 0.75, t, z, dim3),
                at(settings, -0.25, t, z, dim3),
                label,
            );
            if dim3 {
                close(
                    at(settings, t, 0.4, 0.0, true),
                    at(settings, t, 0.4, 1.0, true),
                    label,
                );
                close(
                    at(settings, t, 0.4, 1.0 - eps, true),
                    at(settings, t, 0.4, -eps, true),
                    label,
                );
            }
        }
        assert_seam_continuous(settings, dim3, label);
    }
}

#[track_caller]
fn close(a: f32, b: f32, label: &str) {
    let d = (a - b).abs();
    assert!(d < 1e-5, "{label} seam delta {d} ({a} vs {b})");
}

fn assert_seam_continuous(settings: &NoiseSettings, dim3: bool, label: &str) {
    let eps = 1.0 / 128.0;
    let y = 0.37;
    let z = 0.2;
    let mut max_step = 0.0_f32;
    for i in 0..24 {
        let t = i as f32 / 24.0;
        let step = (at(settings, t + eps, y, z, dim3) - at(settings, t, y, z, dim3)).abs();
        max_step = max_step.max(step);
    }
    let seam = (at(settings, 1.0 - eps, y, z, dim3) - at(settings, 0.0, y, z, dim3)).abs();
    assert!(
        seam <= max_step * 2.0 + 1.0e-3,
        "{label} dim3={dim3} seam jump {seam} exceeds interior step {max_step}"
    );
}

#[test]
fn worley_features_keep_their_invariants() {
    let mut settings = field(NoiseKind::Worley, FractalMode::Single);
    settings.tileable = false;
    settings.jitter = 0.7;
    for metric in [
        DistanceMetric::Euclidean,
        DistanceMetric::Manhattan,
        DistanceMetric::Chebyshev,
    ] {
        settings.metric = metric;
        for i in 0..6 {
            for j in 0..6 {
                let x = -1.2 + i as f32 * 0.55;
                let y = -0.8 + j as f32 * 0.5;
                settings.worley_feature = WorleyFeature::F1;
                let f1 = super::eval_2d(x, y, &settings);
                settings.worley_feature = WorleyFeature::F2;
                let f2 = super::eval_2d(x, y, &settings);
                settings.worley_feature = WorleyFeature::F2MinusF1;
                let edge = super::eval_2d(x, y, &settings);
                assert!(f2 + 1e-5 >= f1, "{metric:?} F2 {f2} < F1 {f1}");
                assert!(edge >= 0.0, "{metric:?} F2-F1 {edge}");
                assert_unit(f1, "f1");
                assert_unit(f2, "f2");
                assert_unit(edge, "edge");
            }
        }
    }

    settings.fractal = FractalMode::Fbm;
    settings.octaves = 3;
    settings.worley_feature = WorleyFeature::F1;
    let f1 = super::eval_2d(0.3, 0.4, &settings);
    settings.worley_feature = WorleyFeature::F2;
    let f2 = super::eval_2d(0.3, 0.4, &settings);
    assert!(f2 + 1e-4 >= f1);

    settings.fractal = FractalMode::Single;
    settings.worley_feature = WorleyFeature::CellId;
    settings.jitter = 0.0;
    settings.scale = 4.0;
    let u = 0.5 / 4.0;
    let a = super::eval_sample_2d(u, u, &settings);
    let b = super::eval_sample_2d(u + 0.03 / 4.0, u + 0.02 / 4.0, &settings);
    assert_eq!(a.cell_id, b.cell_id);
    assert_eq!(a.value.to_bits(), b.value.to_bits());
    assert_ne!(a.cell_id, 0);
}

#[test]
fn sanitizer_repairs_non_finite_inputs_without_panic() {
    let mut settings = NoiseSettings {
        scale: 0.0,
        octaves: 0,
        jitter: -5.0,
        lacunarity: f32::NAN,
        persistence: f32::INFINITY,
        offset: [f32::NEG_INFINITY, f32::NAN],
        dimension: NoiseDimension::D3 { z: f32::NAN },
        warp_strength: f32::INFINITY,
        contrast: f32::NAN,
        brightness: f32::NEG_INFINITY,
        ..NoiseSettings::default()
    };

    let repaired = settings.sanitized();
    assert!(repaired.scale > 0.0);
    assert!((1..=12).contains(&repaired.octaves));
    assert!((0.0..=1.0).contains(&repaired.jitter));
    assert!(repaired.lacunarity.is_finite() && repaired.lacunarity >= 0.25);
    assert!(repaired.persistence.is_finite());
    assert!(repaired.offset[0].is_finite() && repaired.offset[1].is_finite());
    match repaired.dimension {
        NoiseDimension::D3 { z } => assert!(z.is_finite()),
        NoiseDimension::D2 => panic!("dimension dropped"),
    }

    for kind in KINDS {
        settings.kind = kind;
        assert_unit(super::eval_2d(0.2, f32::NAN, &settings), "nan x");
        assert_unit(super::eval_2d(f32::INFINITY, -0.4, &settings), "inf");
        assert_unit(super::eval_3d(0.2, 0.3, f32::NAN, &settings), "nan z");
        assert_unit(
            super::eval_3d(-2.0, 4.0, f32::NEG_INFINITY, &settings),
            "-inf z",
        );
    }
}

#[test]
fn cpu_backend_shape_cancel_threads_and_preview_uv() {
    let settings = NoiseSettings {
        kind: NoiseKind::Perlin,
        fractal: FractalMode::Fbm,
        seed: 3,
        scale: 5.0,
        octaves: 4,
        ..NoiseSettings::default()
    };
    let rgba = render(48, 48, &settings, None);
    assert_eq!(rgba.len(), 48 * 48 * 4);

    let cancel = AtomicBool::new(true);
    let req = request(16, 16, &settings, None);
    let cancelled = CpuBackend
        .render_rgba8(&req, &cancel)
        .expect("cancel status");
    assert!(cancelled.is_none());

    let zero = request(0, 8, &settings, None);
    assert!(matches!(
        CpuBackend.render_rgba8(&zero, &AtomicBool::new(false)),
        Err(NoiseError::InvalidDimensions { .. })
    ));
    let huge = request(u32::MAX, u32::MAX, &settings, None);
    assert!(matches!(
        CpuBackend.render_rgba8(&huge, &AtomicBool::new(false)),
        Err(NoiseError::DimensionsOverflow { .. })
    ));

    let once = render(24, 24, &settings, None);
    let twice = render(24, 24, &settings, None);
    assert_eq!(once, twice);
    let one_thread = render_threads(1, 24, 24, &settings);
    let many_threads = render_threads(4, 24, 24, &settings);
    assert_eq!(one_thread, many_threads);

    for &(w, h) in &[(64_u32, 64_u32), (128, 128)] {
        let image = render(w, h, &settings, None);
        for &(px, py) in &[(0_u32, 0_u32), (1, 3), (10, 20), (w - 1, h - 1)] {
            let u = (px as f32 + 0.5) / w as f32;
            let v = (py as f32 + 0.5) / h as f32;
            let expected = super::math::unit_to_u8(super::eval_2d(u, v, &settings));
            let i = ((py * w + px) * 4) as usize;
            assert_eq!(image[i], expected, "{w}x{h} pixel {px},{py}");
            assert_eq!(image[i + 1], expected);
            assert_eq!(image[i + 2], expected);
            assert_eq!(image[i + 3], 255);
        }
    }
}

#[test]
fn color_modes_invert_contrast_and_brightness_follow_the_scalar() {
    let mut settings = NoiseSettings {
        seed: 9,
        scale: 3.0,
        ..NoiseSettings::default()
    };
    let base = super::eval_2d(0.31, 0.62, &settings);
    settings.invert = true;
    let inverted = super::eval_2d(0.31, 0.62, &settings);
    assert!((inverted - (1.0 - base)).abs() < 1e-5);

    settings.invert = false;
    settings.contrast = 0.0;
    settings.brightness = 0.0;
    assert!((super::eval_2d(0.31, 0.62, &settings) - 0.5).abs() < 1e-5);
    settings.brightness = 0.25;
    assert!((super::eval_2d(0.31, 0.62, &settings) - 0.75).abs() < 1e-5);

    settings.brightness = -0.5;
    settings.color_mode = NoiseColorMode::ColorRamp {
        color_a: [10, 20, 30, 40],
        color_b: [200, 210, 220, 230],
    };
    let black = render(8, 8, &settings, None);
    assert_eq!(&black[0..4], &[10, 20, 30, 40]);
    settings.brightness = 0.5;
    let white = render(8, 8, &settings, None);
    assert_eq!(&white[0..4], &[200, 210, 220, 230]);

    settings.brightness = 0.0;
    settings.contrast = 1.0;
    settings.color_mode = NoiseColorMode::CellColor;
    settings.kind = NoiseKind::Worley;
    settings.fractal = FractalMode::Single;
    settings.worley_feature = WorleyFeature::CellId;
    settings.jitter = 0.0;
    settings.scale = 2.0;
    let image = render(16, 16, &settings, None);
    let u = (1.0 + 0.5) / 16.0;
    let v = (1.0 + 0.5) / 16.0;
    let sample = super::eval_sample_2d(u, v, &settings);
    let i = (16 + 1) * 4;
    assert_eq!(image[i], sample.cell_rgb[0]);
    assert_eq!(image[i + 1], sample.cell_rgb[1]);
    assert_eq!(image[i + 2], sample.cell_rgb[2]);
    assert_eq!(image[i + 3], 255);
    let j = (16 + 2) * 4;
    assert_eq!(image[i], image[j]);
    assert_eq!(image[i + 1], image[j + 1]);
    assert_eq!(image[i + 2], image[j + 2]);
}

#[test]
fn constant_midpoint_warp_matches_no_warp() {
    let settings = NoiseSettings {
        kind: NoiseKind::Simplex,
        seed: 4,
        scale: 5.0,
        octaves: 3,
        warp_strength: 0.0,
        ..NoiseSettings::default()
    };
    let gray = [128_u8, 128, 128, 255].repeat(12 * 12);
    let field = ExternalWarp {
        width: 12,
        height: 12,
        rgba: &gray,
        strength: 0.8,
    };
    let with = render(12, 12, &settings, Some(field));
    let without = render(12, 12, &settings, None);
    assert_eq!(with, without);

    let offset_settings = NoiseSettings {
        offset: [0.6, -0.3],
        tileable: false,
        ..settings
    };
    assert_eq!(
        render(12, 12, &offset_settings, Some(field)),
        render(12, 12, &offset_settings, None)
    );

    let mut pushed = vec![0_u8; 12 * 12 * 4];
    for px in pushed.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[255, 0, 0, 255]);
    }
    let push = ExternalWarp {
        width: 12,
        height: 12,
        rgba: &pushed,
        strength: 0.35,
    };
    let moved = render(12, 12, &settings, Some(push));
    assert_ne!(moved, without);

    let short = ExternalWarp {
        width: 4,
        height: 4,
        rgba: &[0_u8; 8],
        strength: 1.0,
    };
    let req = request(4, 4, &settings, Some(short));
    assert!(matches!(
        CpuBackend.render_rgba8(&req, &AtomicBool::new(false)),
        Err(NoiseError::InvalidWarp { .. })
    ));
}

fn request<'a>(
    width: u32,
    height: u32,
    settings: &NoiseSettings,
    warp: Option<ExternalWarp<'a>>,
) -> NoiseRenderRequest<'a> {
    NoiseRenderRequest {
        width,
        height,
        settings: *settings,
        warp,
    }
}

fn render(
    width: u32,
    height: u32,
    settings: &NoiseSettings,
    warp: Option<ExternalWarp<'_>>,
) -> Vec<u8> {
    let req = request(width, height, settings, warp);
    CpuBackend
        .render_rgba8(&req, &AtomicBool::new(false))
        .expect("render")
        .expect("image")
}

fn render_threads(threads: usize, width: u32, height: u32, settings: &NoiseSettings) -> Vec<u8> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .expect("pool");
    pool.install(|| render(width, height, settings, None))
}

#[cfg(not(feature = "gpu"))]
#[test]
fn gpu_fallback_is_none_without_the_feature() {
    assert!(super::last_gpu_fallback().is_none());
}

#[test]
fn white_and_gaussian_wrap_periodically_when_tileable() {
    let samples = [-0.4_f32, 0.0, 0.2, 0.55, 1.0, 1.35];
    let eps = 1.0 / 64.0;
    for kind in [NoiseKind::White, NoiseKind::Gaussian] {
        let settings = field(kind, FractalMode::Single);
        for &dim3 in &[false, true] {
            for &t in &samples {
                let z = 0.35;
                close(
                    at(&settings, 0.0, t, z, dim3),
                    at(&settings, 1.0, t, z, dim3),
                    &format!("{kind:?}"),
                );
                close(
                    at(&settings, t, 0.0, z, dim3),
                    at(&settings, t, 1.0, z, dim3),
                    &format!("{kind:?}"),
                );
                close(
                    at(&settings, 1.0 - eps, t, z, dim3),
                    at(&settings, -eps, t, z, dim3),
                    &format!("{kind:?}"),
                );
                close(
                    at(&settings, 0.75, t, z, dim3),
                    at(&settings, -0.25, t, z, dim3),
                    &format!("{kind:?}"),
                );
                if dim3 {
                    close(
                        at(&settings, t, 0.4, 0.0, true),
                        at(&settings, t, 0.4, 1.0, true),
                        &format!("{kind:?}"),
                    );
                    close(
                        at(&settings, t, 0.4, 1.0 - eps, true),
                        at(&settings, t, 0.4, -eps, true),
                        &format!("{kind:?}"),
                    );
                }
            }
        }
    }
}

#[test]
fn white_noise_cells_are_uncorrelated_and_uniform() {
    let settings = NoiseSettings {
        kind: NoiseKind::White,
        fractal: FractalMode::Single,
        scale: 64.0,
        seed: 7,
        ..NoiseSettings::default()
    };
    let mut min_v = 1.0_f32;
    let mut max_v = 0.0_f32;
    let mut sum = 0.0_f64;
    let mut count = 0usize;
    let mut prev = 0.0_f32;
    let mut diff_sum = 0.0_f64;
    for y in 0..64 {
        for x in 0..64 {
            let v = super::eval_2d((x as f32 + 0.5) / 64.0, (y as f32 + 0.5) / 64.0, &settings);
            min_v = min_v.min(v);
            max_v = max_v.max(v);
            sum += f64::from(v);
            if count > 0 {
                diff_sum += f64::from((v - prev).abs());
            }
            prev = v;
            count += 1;
        }
    }
    let mean = sum / count as f64;
    let mean_abs_diff = diff_sum / (count - 1) as f64;
    assert!(min_v < 0.02 && max_v > 0.98, "range [{min_v}, {max_v}]");
    assert!((mean - 0.5).abs() < 0.03, "mean {mean}");
    // For i.i.d. Uniform(0,1), E[|X - Y|] = 1/3 ≈ 0.333.
    assert!((mean_abs_diff - 1.0 / 3.0).abs() < 0.04, "mean_abs_diff {mean_abs_diff}");
}

#[test]
fn gaussian_noise_is_centered_bell_curve() {
    let settings = NoiseSettings {
        kind: NoiseKind::Gaussian,
        fractal: FractalMode::Single,
        scale: 64.0,
        seed: 13,
        ..NoiseSettings::default()
    };
    let mut vals = Vec::with_capacity(64 * 64);
    for y in 0..64 {
        for x in 0..64 {
            vals.push(f64::from(super::eval_2d(
                (x as f32 + 0.5) / 64.0,
                (y as f32 + 0.5) / 64.0,
                &settings,
            )));
        }
    }
    let mean = vals.iter().sum::<f64>() / vals.len() as f64;
    let var = vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / vals.len() as f64;
    let std_dev = var.sqrt();
    assert!((mean - 0.5).abs() < 0.02, "mean {mean}");
    assert!((std_dev - 1.0 / 6.0).abs() < 0.025, "std_dev {std_dev}");
}

#[test]
fn film_grain_keeps_uniform_variance_across_cell_centers_and_octaves() {
    let single = NoiseSettings {
        kind: NoiseKind::FilmGrain,
        fractal: FractalMode::Single,
        scale: 1.0,
        seed: 19,
        ..NoiseSettings::default()
    };
    let variance_at_frac = |fx: f32, fy: f32| -> f64 {
        let mut vals = Vec::with_capacity(40 * 40);
        for iy in 0..40 {
            for ix in 0..40 {
                vals.push(f64::from(super::eval_2d(
                    ix as f32 + fx,
                    iy as f32 + fy,
                    &single,
                )));
            }
        }
        let mean = vals.iter().sum::<f64>() / vals.len() as f64;
        vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / vals.len() as f64
    };
    let corner_var = variance_at_frac(0.0, 0.0);
    let center_var = variance_at_frac(0.5, 0.5);
    let ratio = center_var / corner_var;
    assert!(
        (0.75..=1.25).contains(&ratio),
        "corner_var={corner_var:.5}, center_var={center_var:.5}, ratio={ratio:.3}"
    );

    let fbm = NoiseSettings {
        kind: NoiseKind::FilmGrain,
        fractal: FractalMode::Fbm,
        octaves: 4,
        lacunarity: 2.3,
        persistence: 0.55,
        scale: 32.0,
        seed: 19,
        ..NoiseSettings::default()
    };
    let mut single_scaled = single;
    single_scaled.scale = 32.0;
    let spread = |s: &NoiseSettings| -> f64 {
        let mut vals = Vec::with_capacity(64 * 64);
        for y in 0..64 {
            for x in 0..64 {
                vals.push(f64::from(super::eval_2d(
                    (x as f32 + 0.5) / 64.0,
                    (y as f32 + 0.5) / 64.0,
                    s,
                )));
            }
        }
        let mean = vals.iter().sum::<f64>() / vals.len() as f64;
        (vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / vals.len() as f64).sqrt()
    };
    let std1 = spread(&single_scaled);
    let std4 = spread(&fbm);
    let octave_ratio = std4 / std1;
    assert!(
        (0.75..=1.25).contains(&octave_ratio),
        "std1={std1:.4}, std4={std4:.4}, ratio={octave_ratio:.3}"
    );
}

#[test]
fn rgb_color_mode_produces_independent_channels() {
    for kind in [NoiseKind::White, NoiseKind::Gaussian, NoiseKind::FilmGrain] {
        let mut s = NoiseSettings {
            kind,
            fractal: FractalMode::Single,
            scale: 16.0,
            seed: 5,
            color_mode: NoiseColorMode::Rgb,
            ..NoiseSettings::default()
        };
        let rgba_rgb = render(16, 16, &s, None);
        let mut distinct = 0usize;
        for px in rgba_rgb.as_chunks::<4>().0 {
            assert_eq!(px[3], 255);
            if px[0] != px[1] || px[1] != px[2] {
                distinct += 1;
            }
        }
        assert!(distinct > 200, "{kind:?} RGB had only {distinct}/256 non-gray pixels");

        s.color_mode = NoiseColorMode::Grayscale;
        let rgba_gray = render(16, 16, &s, None);
        for px in rgba_gray.as_chunks::<4>().0 {
            assert_eq!(px[0], px[1]);
            assert_eq!(px[1], px[2]);
            assert_eq!(px[3], 255);
        }
    }
}

#[test]
fn non_square_render_keeps_square_cells_and_tiles_seamlessly() {
    // White noise at scale=8 on 128x64 must produce 8x8 px square cells (not 16x8).
    let white = NoiseSettings {
        kind: NoiseKind::White,
        fractal: FractalMode::Single,
        scale: 8.0,
        seed: 7,
        tileable: false,
        color_mode: NoiseColorMode::Rgb,
        ..NoiseSettings::default()
    };
    let img = render(128, 64, &white, None);
    let px = |x: usize, y: usize| -> &[u8] {
        let i = (y * 128 + x) * 4;
        &img[i..i + 4]
    };
    let origin = px(0, 0);
    for x in 1..8 {
        assert_eq!(px(x, 0), origin, "cell stretched/split horizontally at x={x}");
    }
    assert_ne!(px(8, 0), origin, "expected new cell boundary at x=8");
    for y in 1..8 {
        assert_eq!(px(0, y), origin, "cell stretched/split vertically at y={y}");
    }
    assert_ne!(px(0, 8), origin, "expected new cell boundary at y=8");

    // Tileable Perlin on 2:1 (128x64) and 16:9 (96x54) wraps smoothly on both axes.
    for &(w, h) in &[(128_u32, 64_u32), (96, 54)] {
        let s = NoiseSettings {
            kind: NoiseKind::Perlin,
            fractal: FractalMode::Fbm,
            scale: 4.0,
            seed: 11,
            tileable: true,
            ..NoiseSettings::default()
        };
        let t = render(w, h, &s, None);
        let at = |x: u32, y: u32| -> i16 { i16::from(t[((y * w + x) * 4) as usize]) };
        let mut max_seam_x = 0_i16;
        for y in 0..h {
            max_seam_x = max_seam_x.max((at(0, y) - at(w - 1, y)).abs());
        }
        let mut max_seam_y = 0_i16;
        for x in 0..w {
            max_seam_y = max_seam_y.max((at(x, 0) - at(x, h - 1)).abs());
        }
        assert!(max_seam_x < 40, "{w}x{h} x seam too large: {max_seam_x}");
        assert!(max_seam_y < 40, "{w}x{h} y seam too large: {max_seam_y}");
    }

    // External warp on 64x32 must affect both left and right halves using normalized UV.
    let mut warp_rgba = vec![128_u8; 64 * 32 * 4];
    for y in 0..32 {
        for x in 32..64 {
            let i = (y * 64 + x) * 4;
            warp_rgba[i] = 255;
            warp_rgba[i + 1] = 255;
            warp_rgba[i + 2] = 128;
            warp_rgba[i + 3] = 255;
        }
    }
    let s = NoiseSettings {
        kind: NoiseKind::Perlin,
        fractal: FractalMode::Fbm,
        scale: 4.0,
        seed: 5,
        tileable: false,
        ..NoiseSettings::default()
    };
    let plain = render(64, 32, &s, None);
    let warped = render(
        64,
        32,
        &s,
        Some(ExternalWarp {
            width: 64,
            height: 32,
            rgba: &warp_rgba,
            strength: 0.4,
        }),
    );
    let right_diff = (32..64).any(|x| {
        let i = (16 * 64 + x) * 4;
        plain[i..i + 4] != warped[i..i + 4]
    });
    assert!(right_diff, "external warp should affect right half of non-square image");
}
