//! Maps a Noise node onto one [`duckx_noise::NoiseRenderRequest`].
//!
//! Output size is the wired image's full pixel size, or the node's width and
//! height when no image is wired. Preview changes only that pixel count, via
//! [`duckx_core::PreviewResolution::target_dimensions`]. Scale and offset stay
//! in tile UV.

use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::{
    NoiseColorMode, NoiseDimension, NoiseFractal, NoiseKind, NoiseMetric, NoiseParams,
    WorleyFeature,
};
use duckx_noise::{
    AutoBackend, DistanceMetric as EngineMetric, ExternalWarp, FractalMode, NoiseBackend,
    NoiseColorMode as EngineColor, NoiseDimension as EngineDimension, NoiseKind as EngineKind,
    NoiseRenderRequest, NoiseSettings, WorleyFeature as EngineWorley,
};

use crate::decode::DecodedImage;
use crate::node_eval::EvalResolution;

/// Wired image for a Noise node.
///
/// `full_width` and `full_height` are the source pixels before preview.
/// `buffer` is the preview-resolution RGBA this eval already decoded.
pub(crate) struct WiredNoise<'a> {
    pub full_width: u32,
    pub full_height: u32,
    pub buffer: &'a DecodedImage,
}

pub(crate) fn wired_noise<'a>(
    image: Option<&'a DecodedImage>,
    full: Option<(u32, u32)>,
) -> Option<WiredNoise<'a>> {
    let buffer = image?;
    let (full_width, full_height) = full.unwrap_or((buffer.width.max(1), buffer.height.max(1)));
    Some(WiredNoise {
        full_width: full_width.max(1),
        full_height: full_height.max(1),
        buffer,
    })
}

/// One render request. Callers pass params that [`NoiseParams::sanitized`] already repaired.
pub(crate) fn noise_render_request<'a>(
    params: &NoiseParams,
    wired: Option<WiredNoise<'a>>,
    resolution: EvalResolution,
) -> NoiseRenderRequest<'a> {
    let (full_w, full_h) = match wired.as_ref() {
        Some(image) => (image.full_width, image.full_height),
        None => (params.width.max(1), params.height.max(1)),
    };
    let (width, height) = match resolution {
        EvalResolution::Full => (full_w, full_h),
        EvalResolution::Preview(preview) => preview.target_dimensions(full_w, full_h),
    };
    let warp = wired.and_then(|image| {
        if params.warp_strength == 0.0 {
            None
        } else {
            Some(ExternalWarp {
                width: image.buffer.width,
                height: image.buffer.height,
                rgba: image.buffer.rgba.as_ref(),
                strength: params.warp_strength,
            })
        }
    });
    let mut settings = settings_from(params);
    if warp.is_some() {
        settings.warp_strength = 0.0;
    }
    NoiseRenderRequest {
        width,
        height,
        settings,
        warp,
    }
}

pub(crate) fn render_noise(
    params: &NoiseParams,
    wired: Option<WiredNoise<'_>>,
    resolution: EvalResolution,
    cancel: &AtomicBool,
) -> Result<Option<DecodedImage>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let request = noise_render_request(params, wired, resolution);
    let width = request.width;
    let height = request.height;
    match AutoBackend.render_rgba8(&request, cancel) {
        Ok(None) => Ok(None),
        Ok(Some(rgba)) => Ok(Some(DecodedImage::new_rgba(
            width,
            height,
            std::sync::Arc::<[u8]>::from(rgba),
        ))),
        Err(err) => Err(err.to_string()),
    }
}

fn settings_from(params: &NoiseParams) -> NoiseSettings {
    NoiseSettings {
        dimension: match params.dimension {
            NoiseDimension::D2 => EngineDimension::D2,
            NoiseDimension::D3 => EngineDimension::D3 { z: params.z },
        },
        kind: match params.kind {
            NoiseKind::Value => EngineKind::Value,
            NoiseKind::Perlin => EngineKind::Perlin,
            NoiseKind::Simplex => EngineKind::Simplex,
            NoiseKind::Worley => EngineKind::Worley,
            NoiseKind::Clouds => EngineKind::Clouds,
            NoiseKind::Marble => EngineKind::Marble,
            NoiseKind::Wood => EngineKind::Wood,
            NoiseKind::Grunge => EngineKind::Grunge,
            NoiseKind::White => EngineKind::White,
            NoiseKind::Gaussian => EngineKind::Gaussian,
            NoiseKind::FilmGrain => EngineKind::FilmGrain,
        },
        fractal: match params.fractal {
            NoiseFractal::Single => FractalMode::Single,
            NoiseFractal::Fbm => FractalMode::Fbm,
            NoiseFractal::Ridged => FractalMode::Ridged,
            NoiseFractal::Billow => FractalMode::Billow,
            NoiseFractal::Turbulence => FractalMode::Turbulence,
        },
        seed: params.seed,
        scale: params.scale,
        offset: [params.offset_x, params.offset_y],
        tileable: params.tileable,
        octaves: params.octaves,
        lacunarity: params.lacunarity,
        persistence: params.persistence,
        metric: match params.metric {
            NoiseMetric::Euclidean => EngineMetric::Euclidean,
            NoiseMetric::Manhattan => EngineMetric::Manhattan,
            NoiseMetric::Chebyshev => EngineMetric::Chebyshev,
        },
        worley_feature: match params.worley_feature {
            WorleyFeature::F1 => EngineWorley::F1,
            WorleyFeature::F2 => EngineWorley::F2,
            WorleyFeature::F2MinusF1 => EngineWorley::F2MinusF1,
            WorleyFeature::SmoothF1 => EngineWorley::SmoothF1,
            WorleyFeature::CellId => EngineWorley::CellId,
        },
        jitter: params.jitter,
        warp_strength: params.warp_strength,
        warp_scale: params.warp_scale,
        contrast: params.contrast,
        brightness: params.brightness,
        invert: params.invert,
        color_mode: match params.color_mode {
            NoiseColorMode::Grayscale => EngineColor::Grayscale,
            NoiseColorMode::ColorRamp => EngineColor::ColorRamp {
                color_a: params.color_a,
                color_b: params.color_b,
            },
            NoiseColorMode::CellColor => EngineColor::CellColor,
            NoiseColorMode::Rgb => EngineColor::Rgb,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    use duckx_core::{
        Document, NodeKind, NodeParams, NodePayload, NoiseFractal, NoiseParams, ObjectId, Payload,
        PreviewResolution, SocketKey, Transform2D,
    };
    use duckx_noise::{FractalMode, NoiseDimension, NoiseKind, NoiseSettings, eval_2d};
    use image::ImageEncoder;
    use image::codecs::png::PngEncoder;

    use super::*;
    use crate::node_eval::{
        EvalResolution, NodeEvalEngine, NodeEvalEvent, NodeEvalSnapshot, NodeJobLane,
        eval_snapshot_blocking,
    };
    use crate::node_ops::{PixelRequest, RGB_NATIVE_SIZE};

    fn grain(seed: u32, width: u32, height: u32) -> NoiseParams {
        NoiseParams {
            width,
            height,
            seed,
            scale: 3.5,
            offset_x: 0.15,
            offset_y: -0.2,
            fractal: NoiseFractal::Single,
            octaves: 1,
            warp_scale: 1.0,
            ..NoiseParams::default()
        }
    }

    fn oracle(params: &NoiseParams) -> NoiseSettings {
        NoiseSettings {
            dimension: NoiseDimension::D2,
            kind: NoiseKind::Perlin,
            fractal: FractalMode::Single,
            seed: params.seed,
            scale: params.scale,
            offset: [params.offset_x, params.offset_y],
            tileable: false,
            octaves: 1,
            lacunarity: params.lacunarity,
            persistence: params.persistence,
            metric: duckx_noise::DistanceMetric::Euclidean,
            worley_feature: duckx_noise::WorleyFeature::F1,
            jitter: params.jitter,
            warp_strength: params.warp_strength,
            warp_scale: params.warp_scale,
            contrast: params.contrast,
            brightness: params.brightness,
            invert: params.invert,
            color_mode: duckx_noise::NoiseColorMode::Grayscale,
        }
    }

    fn assert_matches_eval_2d(image: &DecodedImage, params: &NoiseParams) {
        let settings = oracle(params);
        let w = image.width;
        let h = image.height;
        assert_eq!(image.rgba.len(), (w as usize) * (h as usize) * 4);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = duckx_noise::render_uv(x, y, w, h, settings.tileable);
                let expected = eval_2d(u, v, &settings);
                let expected_u8 = (expected.clamp(0.0, 1.0) * 255.0).round() as i16;
                let i = ((y * w + x) * 4) as usize;
                let px = &image.rgba[i..i + 4];
                assert_eq!(px[1], px[0]);
                assert_eq!(px[2], px[0]);
                assert_eq!(px[3], 255);
                assert!(
                    (px[0] as i16 - expected_u8).abs() <= 1,
                    "pixel ({x},{y}) gray {} vs {expected_u8}",
                    px[0]
                );
            }
        }
    }

    struct EvalOut {
        image: DecodedImage,
        full_dims: (u32, u32),
    }

    fn eval_engine(
        engine: &mut NodeEvalEngine,
        doc: &Document,
        sink: ObjectId,
        resolution: EvalResolution,
    ) -> EvalOut {
        let snap = NodeEvalSnapshot::capture(doc, sink, resolution, None, |_| None).unwrap();
        let (job_id, _) = engine.submit(NodeJobLane::Preview, snap);
        let start = Instant::now();
        loop {
            for ev in engine.poll() {
                match ev {
                    NodeEvalEvent::Finished {
                        sink_id,
                        job_id: id,
                        image,
                        full_dims,
                        ..
                    } if sink_id == sink && id == job_id => {
                        return EvalOut { image, full_dims };
                    }
                    NodeEvalEvent::Failed {
                        sink_id,
                        job_id: id,
                        error,
                        ..
                    } if sink_id == sink && id == job_id => {
                        panic!("{error}");
                    }
                    NodeEvalEvent::Cancelled {
                        sink_id,
                        job_id: id,
                        ..
                    } if sink_id == sink && id == job_id => {
                        panic!("evaluation cancelled");
                    }
                    _ => {}
                }
            }
            if start.elapsed() > Duration::from_secs(30) {
                panic!("timed out waiting for noise eval");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn add_noise(doc: &mut Document, params: NoiseParams) -> ObjectId {
        doc.add_node(
            "Grain",
            NodePayload::from_params(NodeParams::Noise(params), false),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap()
    }

    fn add_sink(doc: &mut Document) -> ObjectId {
        doc.add_node(
            "Out",
            NodePayload::new(NodeKind::ImageOutput),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap()
    }

    fn set_noise(doc: &mut Document, id: ObjectId, params: NoiseParams) {
        doc.replace_payload(
            id,
            Payload::Node(NodePayload::from_params(NodeParams::Noise(params), false)),
        );
    }

    fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(rgba, w, h, image::ExtendedColorType::Rgba8)
            .unwrap();
        out
    }

    fn checker(w: u32, h: u32, invert: bool) -> Vec<u8> {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let on = ((x + y) & 1) == 0;
                let g = if on ^ invert { 0 } else { 255 };
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[g, g, g, 255]);
            }
        }
        rgba
    }

    #[test]
    fn noise_node_matches_eval_2d_and_changes_with_seed() {
        let params = grain(4, 17, 9);
        let mut doc = Document::new();
        let noise = add_noise(&mut doc, params);
        let sink = add_sink(&mut doc);
        doc.connect(noise, SocketKey::IMAGE, sink, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();
        let full = EvalResolution::Full;
        let first = eval_engine(&mut engine, &doc, sink, full);
        assert_eq!(first.full_dims, (17, 9));
        assert_eq!((first.image.width, first.image.height), (17, 9));
        assert_matches_eval_2d(&first.image, &params);

        let second = eval_engine(&mut engine, &doc, sink, full);
        assert_eq!(&*first.image.rgba, &*second.image.rgba);

        let value = doc
            .add_node(
                "Seed",
                NodePayload::from_params(NodeParams::Value { value: 4.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(value, SocketKey::VALUE, noise, SocketKey::SEED)
            .unwrap();
        let wired_same = eval_engine(&mut engine, &doc, sink, full);
        assert_eq!(&*first.image.rgba, &*wired_same.image.rgba);

        doc.replace_payload(
            value,
            Payload::Node(NodePayload::from_params(
                NodeParams::Value { value: 19.0 },
                false,
            )),
        );
        let wired_other = eval_engine(&mut engine, &doc, sink, full);
        assert_ne!(&*first.image.rgba, &*wired_other.image.rgba);
    }

    #[test]
    fn noise_preview_halves_each_axis_and_matches_preview_uv() {
        let params = grain(4, 17, 9);
        let mut doc = Document::new();
        let noise = add_noise(&mut doc, params);
        let sink = add_sink(&mut doc);
        doc.connect(noise, SocketKey::IMAGE, sink, SocketKey::IMAGE)
            .unwrap();
        let resolution = EvalResolution::Preview(PreviewResolution::Percent(50));
        let snap = NodeEvalSnapshot::capture(&doc, sink, resolution, None, |_| None).unwrap();
        let image = eval_snapshot_blocking(&snap, None).unwrap();
        let (w, h) = PreviewResolution::Percent(50).target_dimensions(17, 9);
        assert_eq!((w, h), (9, 5));
        assert_eq!((image.width, image.height), (w, h));
        assert_matches_eval_2d(&image, &params);
    }

    #[test]
    fn noise_warp_scale_follows_the_node_not_the_engine_default() {
        let mut doc = Document::new();
        let mut params = grain(2, 16, 16);
        params.warp_strength = 1.0;
        params.warp_scale = 1.0;
        let noise = add_noise(&mut doc, params);
        let sink = add_sink(&mut doc);
        doc.connect(noise, SocketKey::IMAGE, sink, SocketKey::IMAGE)
            .unwrap();
        let snap = NodeEvalSnapshot::capture(&doc, sink, EvalResolution::Full, None, |_| None)
            .unwrap();
        let at_one = eval_snapshot_blocking(&snap, None).unwrap();

        params.warp_scale = 2.0;
        set_noise(&mut doc, noise, params);
        let snap = NodeEvalSnapshot::capture(&doc, sink, EvalResolution::Full, None, |_| None)
            .unwrap();
        let at_two = eval_snapshot_blocking(&snap, None).unwrap();
        assert_ne!(&*at_one.rgba, &*at_two.rgba);
    }

    #[test]
    fn wired_image_sets_noise_size_and_warps_when_strength_is_set() {
        let mut params = grain(3, 64, 48);
        params.warp_strength = 0.0;
        let mut doc = Document::new();
        let noise = add_noise(&mut doc, params);
        let sink = add_sink(&mut doc);
        doc.connect(noise, SocketKey::IMAGE, sink, SocketKey::IMAGE)
            .unwrap();
        let image_a = doc
            .add_image(
                "A",
                8.0,
                6.0,
                &png(8, 6, &checker(8, 6, false)),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let image_b = doc
            .add_image(
                "B",
                8.0,
                6.0,
                &png(8, 6, &checker(8, 6, true)),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(image_a, SocketKey::IMAGE, noise, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();
        let full = EvalResolution::Full;
        let plain_a = eval_engine(&mut engine, &doc, sink, full);
        assert_eq!(plain_a.full_dims, (8, 6));
        assert_eq!((plain_a.image.width, plain_a.image.height), (8, 6));

        let wire = doc.connection_to_input(noise, SocketKey::IMAGE).unwrap().0;
        doc.disconnect(wire);
        doc.connect(image_b, SocketKey::IMAGE, noise, SocketKey::IMAGE)
            .unwrap();
        let plain_b = eval_engine(&mut engine, &doc, sink, full);
        assert_eq!(&*plain_a.image.rgba, &*plain_b.image.rgba);

        let mid_gray = doc
            .add_image(
                "Mid",
                8.0,
                6.0,
                &png(8, 6, &[128_u8, 128, 128, 255].repeat(8 * 6)),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let wire = doc.connection_to_input(noise, SocketKey::IMAGE).unwrap().0;
        doc.disconnect(wire);
        doc.connect(mid_gray, SocketKey::IMAGE, noise, SocketKey::IMAGE)
            .unwrap();
        params.warp_strength = 1.5;
        set_noise(&mut doc, noise, params);
        let mid_warped = eval_engine(&mut engine, &doc, sink, full);
        assert_eq!(&*plain_b.image.rgba, &*mid_warped.image.rgba);

        let wire = doc.connection_to_input(noise, SocketKey::IMAGE).unwrap().0;
        doc.disconnect(wire);
        doc.connect(image_b, SocketKey::IMAGE, noise, SocketKey::IMAGE)
            .unwrap();
        let warped_b = eval_engine(&mut engine, &doc, sink, full);
        assert_ne!(&*plain_b.image.rgba, &*warped_b.image.rgba);
        assert_eq!((warped_b.image.width, warped_b.image.height), (8, 6));

        let wire = doc.connection_to_input(noise, SocketKey::IMAGE).unwrap().0;
        doc.disconnect(wire);
        doc.connect(image_a, SocketKey::IMAGE, noise, SocketKey::IMAGE)
            .unwrap();
        let warped_a = eval_engine(&mut engine, &doc, sink, full);
        assert_ne!(&*warped_a.image.rgba, &*warped_b.image.rgba);

        let preview = eval_engine(
            &mut engine,
            &doc,
            sink,
            EvalResolution::Preview(PreviewResolution::Percent(50)),
        );
        let expected = PreviewResolution::Percent(50).target_dimensions(8, 6);
        assert_eq!(preview.full_dims, (8, 6));
        assert_eq!(
            (preview.image.width, preview.image.height),
            expected,
            "preview uses the image's full size, then target_dimensions"
        );
        assert_eq!(expected, (4, 3));
    }

    #[test]
    fn noise_cancel_returns_none() {
        let cancel = AtomicBool::new(true);
        let params = grain(1, 8, 8);
        let stopped = render_noise(&params, None, EvalResolution::Full, &cancel).unwrap();
        assert!(stopped.is_none());

        let images = std::collections::HashMap::new();
        let node = NodeParams::Noise(params);
        let req = PixelRequest {
            images: &images,
            params: &node,
            resize_to: None,
            color_size: (512, 512),
            rgb_size: (RGB_NATIVE_SIZE, RGB_NATIVE_SIZE),
            blank_size: (1, 1),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel: &cancel,
        };
        assert!(matches!(crate::node_ops::apply(&req), Ok(None)));
    }

    #[test]
    fn white_rgb_gaussian_mono_and_film_grain_render_through_graph() {
        let cases = [
            (
                "white_rgb",
                NoiseParams {
                    kind: duckx_core::NoiseKind::White,
                    fractal: NoiseFractal::Single,
                    octaves: 1,
                    scale: 16.0,
                    seed: 1,
                    color_mode: NoiseColorMode::Rgb,
                    width: 16,
                    height: 16,
                    ..NoiseParams::default()
                },
                true,
            ),
            (
                "gaussian_mono",
                NoiseParams {
                    kind: duckx_core::NoiseKind::Gaussian,
                    fractal: NoiseFractal::Single,
                    octaves: 1,
                    scale: 16.0,
                    seed: 2,
                    color_mode: NoiseColorMode::Grayscale,
                    width: 16,
                    height: 16,
                    ..NoiseParams::default()
                },
                false,
            ),
            (
                "film_grain_mono",
                NoiseParams {
                    kind: duckx_core::NoiseKind::FilmGrain,
                    fractal: NoiseFractal::Fbm,
                    octaves: 3,
                    scale: 16.0,
                    lacunarity: 2.3,
                    persistence: 0.55,
                    seed: 3,
                    color_mode: NoiseColorMode::Grayscale,
                    width: 16,
                    height: 16,
                    ..NoiseParams::default()
                },
                false,
            ),
            (
                "film_grain_rgb",
                NoiseParams {
                    kind: duckx_core::NoiseKind::FilmGrain,
                    fractal: NoiseFractal::Fbm,
                    octaves: 2,
                    scale: 16.0,
                    seed: 4,
                    color_mode: NoiseColorMode::Rgb,
                    width: 16,
                    height: 16,
                    ..NoiseParams::default()
                },
                true,
            ),
        ];

        for (label, params, expect_rgb) in cases {
            let mut doc = Document::new();
            let noise = add_noise(&mut doc, params);
            let sink = add_sink(&mut doc);
            doc.connect(noise, SocketKey::IMAGE, sink, SocketKey::IMAGE)
                .unwrap();
            let snap =
                NodeEvalSnapshot::capture(&doc, sink, EvalResolution::Full, None, |_| None)
                    .unwrap();
            let image = eval_snapshot_blocking(&snap, None).unwrap();
            assert_eq!((image.width, image.height), (16, 16), "{label}");
            let non_gray = image
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[0] != px[1] || px[1] != px[2])
                .count();
            if expect_rgb {
                assert!(non_gray > 200, "{label} non_gray={non_gray}");
            } else {
                assert_eq!(non_gray, 0, "{label} expected monochrome");
            }
        }
    }
}
