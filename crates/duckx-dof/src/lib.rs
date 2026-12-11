//! Clean-room CPU depth-of-field engine for Duckx Canvas.
//!
//! The engine renders a layered thin-lens defocus. A signed circle of
//! confusion is computed from a depth map, the image is split into a sharp
//! focus layer plus far and near layers, each layer is blurred with an exact
//! disc kernel, and the result is composited back to front.
//!
//! The public surface is intentionally small: [`DofImage`], [`DofSettings`],
//! the [`DofBackend`] trait, [`CpuBackend`] and, with the default `gpu`
//! feature, `GpuBackend` (wgpu compute with automatic CPU fallback).
//! [`AutoBackend`] is the best backend the build has.

mod coc;
mod color;
mod disc;
#[cfg(feature = "gpu")]
mod gpu;
mod image;
mod layers;
mod nearest;
mod pyramid;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

pub use coc::depth_luma;
#[cfg(feature = "gpu")]
pub use gpu::{GpuBackend, gpu_adapter, last_gpu_fallback};

/// The preferred backend for this build: [`GpuBackend`] with CPU fallback
/// when the `gpu` feature is on, otherwise [`CpuBackend`].
#[cfg(feature = "gpu")]
pub type AutoBackend = GpuBackend;
/// The preferred backend for this build: [`CpuBackend`] (the `gpu` feature
/// is off).
#[cfg(not(feature = "gpu"))]
pub type AutoBackend = CpuBackend;

/// A borrowed straight-alpha sRGB RGBA8 image.
#[derive(Clone, Copy, Debug)]
pub struct DofImage<'a> {
    pub width: u32,
    pub height: u32,
    /// Straight (non-premultiplied) sRGB RGBA data.
    pub rgba: &'a [u8],
}

/// Rendering quality preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Quality {
    /// Fast mode, used for scaled previews.
    Preview,
    /// Default full-quality mode.
    #[default]
    High,
}

/// Depth-of-field controls. All sizes are authored pixels unless noted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DofSettings {
    /// Focal depth in the same units as the depth-map luma (`0..=1`).
    pub focus: f32,
    /// Total width of the sharp band around `focus` (`0..=1`).
    pub range: f32,
    /// Far-field blur size (`0..=128`); the uniform radius without a depth map.
    pub size: f32,
    /// Optional clamp for `|CoC|` (`0..=128`); `None` means the same as `size`.
    pub max_size: Option<f32>,
    /// Buffer pixels per authored pixel (1.0 full resolution).
    pub scale: f32,
    /// Quality preset.
    pub quality: Quality,
    /// Blur in linear light (true) or directly on sRGB code values (false).
    pub linear_light: bool,
}

impl Default for DofSettings {
    fn default() -> Self {
        Self {
            focus: 0.5,
            range: 0.0,
            size: 16.0,
            max_size: None,
            scale: 1.0,
            quality: Quality::High,
            linear_light: true,
        }
    }
}

/// Errors returned by the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DofError {
    /// The image or depth buffer had invalid dimensions or data.
    InvalidImage(String),
}

impl fmt::Display for DofError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidImage(message) => write!(f, "invalid image: {message}"),
        }
    }
}

impl std::error::Error for DofError {}

/// A rendering backend for depth of field.
pub trait DofBackend: Send + Sync {
    /// Renders straight sRGB RGBA8 output of the same dimensions as `image`.
    ///
    /// Returns `Ok(None)` when `cancel` was observed during the render.
    fn render(
        &self,
        image: &DofImage<'_>,
        depth: Option<&DofImage<'_>>,
        settings: &DofSettings,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, DofError>;
}

/// CPU rendering backend.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuBackend;

impl DofBackend for CpuBackend {
    fn render(
        &self,
        image: &DofImage<'_>,
        depth: Option<&DofImage<'_>>,
        settings: &DofSettings,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, DofError> {
        render(image, depth, settings, cancel)
    }
}

/// Convenience wrapper around [`CpuBackend`].
pub fn render(
    image: &DofImage<'_>,
    depth: Option<&DofImage<'_>>,
    settings: &DofSettings,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, DofError> {
    if cancel.load(Ordering::Relaxed) {
        validate(image, "image")?;
        if let Some(depth) = depth {
            validate(depth, "depth")?;
        }
        return Ok(None);
    }
    match prepare(image, depth, settings)? {
        Prepared::Done(out) => Ok(Some(out)),
        Prepared::Work(work) => Ok(render_cpu(image, &work, cancel)),
    }
}

/// Result of the shared, backend-independent preparation step.
pub(crate) enum Prepared {
    /// Nothing to blur; this is the final image.
    Done(Vec<u8>),
    /// Work for a backend.
    Work(Work),
}

/// Sanitized settings plus the CoC field (`None` without a depth map).
pub(crate) struct Work {
    pub(crate) settings: DofSettings,
    pub(crate) coc: Option<Vec<f32>>,
}

/// Validates the inputs, sanitizes settings and computes the CoC field.
pub(crate) fn prepare(
    image: &DofImage<'_>,
    depth: Option<&DofImage<'_>>,
    settings: &DofSettings,
) -> Result<Prepared, DofError> {
    validate(image, "image")?;
    if let Some(depth) = depth {
        validate(depth, "depth")?;
    }
    let settings = sanitize(settings);
    let n = image.width as usize * image.height as usize;
    let passthrough = || Ok(Prepared::Done(image.rgba[..n * 4].to_vec()));

    let Some(depth) = depth else {
        let radius = layers::uniform_radius(&settings);
        if radius <= 0.0 || !radius.is_finite() {
            return passthrough();
        }
        return Ok(Prepared::Work(Work {
            settings,
            coc: None,
        }));
    };

    let model = coc::CocModel::from_settings(&settings);
    let coc: Vec<f32> = coc::resample_depth(depth, image.width, image.height)
        .into_par_iter()
        .map(|sample| sample.map_or(0.0, |z| model.coc(z)))
        .collect();
    let max_abs = coc.par_iter().map(|c| c.abs()).reduce(|| 0.0_f32, f32::max);
    if max_abs <= 0.0 {
        return passthrough();
    }
    Ok(Prepared::Work(Work {
        settings,
        coc: Some(coc),
    }))
}

/// Runs prepared work on the CPU. Returns `None` when cancelled.
pub(crate) fn render_cpu(
    image: &DofImage<'_>,
    work: &Work,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    let w = image.width as usize;
    let h = image.height as usize;
    let n = w * h;
    let settings = &work.settings;
    let lut = color::lut(settings.linear_light);
    let col: Vec<[f32; 4]> = (0..n)
        .into_par_iter()
        .map(|p| {
            let base = p * 4;
            let a = image.rgba[base + 3] as f32 / 255.0;
            [
                lut.to_lin[image.rgba[base] as usize] * a,
                lut.to_lin[image.rgba[base + 1] as usize] * a,
                lut.to_lin[image.rgba[base + 2] as usize] * a,
                a,
            ]
        })
        .collect();

    let (coc, has_depth) = match &work.coc {
        Some(coc) => (coc.as_slice(), true),
        None => (&[][..], false),
    };
    let acc = layers::render_layers(&col, coc, w, h, settings, has_depth, cancel)?;

    let mut out = vec![0_u8; n * 4];
    out.par_chunks_mut(4).enumerate().for_each(|(p, dst)| {
        let a = acc.px[p][3].clamp(0.0, 1.0);
        if a <= 1.0 / 512.0 {
            dst.copy_from_slice(&[0, 0, 0, 0]);
        } else {
            let inv = 1.0 / a;
            dst[0] = lut.encode(acc.px[p][0] * inv);
            dst[1] = lut.encode(acc.px[p][1] * inv);
            dst[2] = lut.encode(acc.px[p][2] * inv);
            dst[3] = (a * 255.0).round() as u8;
        }
    });
    Some(out)
}

fn validate(image: &DofImage<'_>, name: &str) -> Result<(), DofError> {
    if image.width == 0 || image.height == 0 {
        return Err(DofError::InvalidImage(format!(
            "{name} has zero width or height"
        )));
    }
    let need = (image.width as usize)
        .checked_mul(image.height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| DofError::InvalidImage(format!("{name} dimensions overflow")))?;
    if image.rgba.len() < need {
        return Err(DofError::InvalidImage(format!(
            "{name} data is too short: {} < {need}",
            image.rgba.len()
        )));
    }
    Ok(())
}

fn sanitize(settings: &DofSettings) -> DofSettings {
    let mut out = *settings;
    if !out.focus.is_finite() {
        out.focus = 0.5;
    }
    if !out.range.is_finite() {
        out.range = 0.0;
    }
    if !out.size.is_finite() {
        out.size = 16.0;
    }
    out.focus = out.focus.clamp(0.0, 1.0);
    out.range = out.range.clamp(0.0, 1.0);
    out.size = out.size.clamp(0.0, 128.0);
    out.max_size = match out.max_size {
        Some(v) if v.is_finite() => Some(v.clamp(0.0, 128.0)),
        _ => None,
    };
    out.scale = if out.scale.is_finite() && out.scale > 0.0 {
        out.scale
    } else {
        1.0
    };
    out
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::{CpuBackend, DofBackend, DofError, DofImage, DofSettings};

    fn solid(w: usize, h: usize, px: [u8; 4]) -> Vec<u8> {
        px.repeat(w * h)
    }

    fn depth_map(w: usize, h: usize, luma: u8) -> Vec<u8> {
        solid(w, h, [luma, luma, luma, 255])
    }

    fn run(
        rgba: &[u8],
        w: usize,
        h: usize,
        depth: Option<(&[u8], usize, usize)>,
        settings: DofSettings,
    ) -> Option<Vec<u8>> {
        let image = DofImage {
            width: w as u32,
            height: h as u32,
            rgba,
        };
        let depth_img = depth.map(|(d, dw, dh)| DofImage {
            width: dw as u32,
            height: dh as u32,
            rgba: d,
        });
        let cancel = AtomicBool::new(false);
        CpuBackend
            .render(&image, depth_img.as_ref(), &settings, &cancel)
            .expect("render")
    }

    fn at(buf: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
        let i = (y * w + x) * 4;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    fn downsample_rgba(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for y in (0..h).step_by(2) {
            for x in (0..w).step_by(2) {
                for c in 0..4 {
                    let mut sum = 0_u32;
                    let mut count = 0_u32;
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let sx = (x + dx).min(w - 1);
                            let sy = (y + dy).min(h - 1);
                            sum += rgba[(sy * w + sx) * 4 + c] as u32;
                            count += 1;
                        }
                    }
                    out.push((sum / count) as u8);
                }
            }
        }
        out
    }

    #[test]
    fn zero_blur_is_passthrough() {
        let w = 24;
        let h = 16;
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i * 7) as u8, (i * 3) as u8, (i * 5) as u8, 255])
            .collect();
        let settings = DofSettings {
            size: 0.0,
            ..DofSettings::default()
        };
        assert_eq!(run(&rgba, w, h, None, settings), Some(rgba.clone()));

        let depth = depth_map(w, h, 128);
        let settings = DofSettings {
            focus: 128.0 / 255.0,
            range: 0.02,
            size: 12.0,
            ..DofSettings::default()
        };
        assert_eq!(run(&rgba, w, h, Some((&depth, w, h)), settings), Some(rgba));
    }

    #[test]
    fn uniform_image_stays_uniform_with_any_depth() {
        let w = 32;
        let h = 32;
        let rgba = solid(w, h, [100, 150, 200, 255]);
        let mut depth = vec![0_u8; 16 * 16 * 4];
        for (i, px) in depth.chunks_mut(4).enumerate() {
            let v = ((i * 37) % 256) as u8;
            px.copy_from_slice(&[v, v, v, 255]);
        }
        let settings = DofSettings {
            focus: 0.4,
            range: 0.1,
            size: 8.0,
            ..DofSettings::default()
        };
        let out = run(&rgba, w, h, Some((&depth, 16, 16)), settings).expect("render");
        for y in 0..h {
            for x in 0..w {
                let p = at(&out, w, x, y);
                assert!((p[0] as i32 - 100).abs() <= 1, "x={x} y={y} {p:?}");
                assert!((p[1] as i32 - 150).abs() <= 1, "x={x} y={y} {p:?}");
                assert!((p[2] as i32 - 200).abs() <= 1, "x={x} y={y} {p:?}");
                assert!((p[3] as i32 - 255).abs() <= 1, "x={x} y={y} {p:?}");
            }
        }
    }

    #[test]
    fn uniform_2d_blur_spreads() {
        let w = 32;
        let h = 32;
        let mut rgba = solid(w, h, [0, 0, 0, 255]);
        for y in 12..20 {
            for x in 12..20 {
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let settings = DofSettings {
            size: 6.0,
            ..DofSettings::default()
        };
        let out = run(&rgba, w, h, None, settings).expect("render");
        assert!(at(&out, w, 8, 16)[0] > 0, "4 px outside should glow");
        assert_eq!(at(&out, w, 2, 16)[0], 0, "10 px away stays black");
    }

    #[test]
    fn focused_foreground_is_not_contaminated() {
        let w = 48;
        let h = 48;
        let mut rgba = solid(w, h, [0, 255, 0, 255]);
        for y in 0..h {
            for x in 0..24 {
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        let mut depth = solid(w, h, [0, 0, 0, 255]);
        for y in 0..h {
            for x in 0..w {
                let v = if x < 24 { 51 } else { 204 };
                let i = (y * w + x) * 4;
                depth[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let settings = DofSettings {
            focus: 0.2,
            range: 0.0,
            size: 12.0,
            ..DofSettings::default()
        };
        let out = run(&rgba, w, h, Some((&depth, w, h)), settings).expect("render");
        for y in 8..40 {
            for x in 0..22 {
                let p = at(&out, w, x, y);
                assert!(
                    (p[0] as i32 - 255).abs() <= 2 && p[1] <= 2 && p[2] <= 2 && p[3] == 255,
                    "red bleed at ({x},{y}): {p:?}"
                );
            }
        }
        let mixed = at(&out, w, 25, 24);
        assert!(mixed[1] > 0, "blurred background expected: {mixed:?}");
    }

    #[test]
    fn occluder_does_not_darken_background() {
        let w = 64;
        let h = 64;
        let mut base = solid(w, h, [0, 0, 0, 255]);
        for y in 0..h {
            for x in 56..64 {
                let i = (y * w + x) * 4;
                base[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let depth = depth_map(w, h, 255);
        let settings = DofSettings {
            focus: 0.3,
            range: 0.0,
            size: 20.0,
            ..DofSettings::default()
        };
        let without = run(&base, w, h, Some((&depth, w, h)), settings).expect("render");

        let mut with_square = base.clone();
        for y in 24..40 {
            for x in 16..32 {
                let i = (y * w + x) * 4;
                with_square[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        let mut depth_square = depth.clone();
        for y in 24..40 {
            for x in 16..32 {
                let i = (y * w + x) * 4;
                depth_square[i..i + 4].copy_from_slice(&[77, 77, 77, 255]);
            }
        }
        let with = run(&with_square, w, h, Some((&depth_square, w, h)), settings).expect("render");

        for (x, y) in [(13, 32), (13, 28), (13, 36)] {
            let a = at(&without, w, x, y);
            let b = at(&with, w, x, y);
            let la = a[0] as f32 + a[1] as f32 + a[2] as f32;
            let lb = b[0] as f32 + b[1] as f32 + b[2] as f32;
            assert!(
                lb + 6.0 >= la,
                "dark ring at ({x},{y}): without {a:?} with {b:?}"
            );
        }
        let red = at(&with, w, 24, 32);
        assert!(
            (red[0] as i32 - 255).abs() <= 2 && red[1] <= 2 && red[2] <= 2,
            "square must stay red: {red:?}"
        );
    }

    #[test]
    fn blurred_foreground_feathers_over_sharp_background() {
        let w = 64;
        let h = 64;
        let mut rgba = solid(w, h, [0, 0, 0, 255]);
        for y in 0..h {
            for x in 0..w {
                let on = ((x / 4) + (y / 4)) % 2 == 0;
                let v = if on { 255 } else { 0 };
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let mut depth = depth_map(w, h, 204);
        for y in 24..40 {
            for x in 24..40 {
                let i = (y * w + x) * 4;
                depth[i..i + 4].copy_from_slice(&[51, 51, 51, 255]);
            }
        }
        for y in 24..40 {
            for x in 24..40 {
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[128, 128, 128, 255]);
            }
        }
        let settings = DofSettings {
            focus: 0.8,
            range: 0.0,
            size: 10.0,
            ..DofSettings::default()
        };
        let out = run(&rgba, w, h, Some((&depth, w, h)), settings).expect("render");

        let far = at(&out, w, 5, 5);
        assert!(
            far[0] <= 3 || far[0] >= 252,
            "distant checker must stay exact: {far:?}"
        );
        let edge = at(&out, w, 22, 32);
        assert!(
            edge[0] > 3 && edge[0] < 252,
            "foreground edge should feather: {edge:?}"
        );
        let centre = at(&out, w, 32, 32);
        assert!(
            (centre[0] as i32 - 128).abs() <= 3,
            "square centre grey: {centre:?}"
        );
        for y in 0..h {
            for x in 0..w {
                assert_eq!(at(&out, w, x, y)[3], 255, "alpha hole at ({x},{y})");
            }
        }
    }

    #[test]
    fn wide_range_keeps_everything_sharp() {
        let w = 48;
        let h = 48;
        let mut rgba = solid(w, h, [0, 0, 0, 255]);
        for y in 20..28 {
            for x in 20..28 {
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let depth = depth_map(w, h, 102);
        let sharp = DofSettings {
            focus: 0.5,
            range: 1.0,
            size: 12.0,
            ..DofSettings::default()
        };
        let out = run(&rgba, w, h, Some((&depth, w, h)), sharp).expect("render");
        assert_eq!(out, rgba);

        let blurred = DofSettings {
            range: 0.0,
            ..sharp
        };
        let out = run(&rgba, w, h, Some((&depth, w, h)), blurred).expect("render");
        assert!(at(&out, w, 18, 24)[0] > 0, "range 0 should blur");
    }

    #[test]
    fn max_size_limits_blur() {
        let w = 48;
        let h = 48;
        let mut rgba = solid(w, h, [0, 0, 0, 255]);
        for y in 20..28 {
            for x in 20..28 {
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let depth = depth_map(w, h, 255);
        let unlimited = DofSettings {
            focus: 0.2,
            range: 0.0,
            size: 40.0,
            max_size: None,
            ..DofSettings::default()
        };
        let limited = DofSettings {
            max_size: Some(2.0),
            ..unlimited
        };
        let far = run(&rgba, w, h, Some((&depth, w, h)), unlimited).expect("render");
        let near = run(&rgba, w, h, Some((&depth, w, h)), limited).expect("render");
        assert!(at(&far, w, 7, 24)[0] > 0, "large blur should reach 12 px");
        assert_eq!(at(&near, w, 7, 24)[0], 0, "max_size clamps blur");
    }

    #[test]
    fn scale_matches_downsampled_render() {
        let w = 64;
        let h = 64;
        let mut rgba = solid(w, h, [0, 0, 0, 255]);
        for y in 24..40 {
            for x in 24..40 {
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let full_settings = DofSettings {
            size: 8.0,
            ..DofSettings::default()
        };
        let full = run(&rgba, w, h, None, full_settings).expect("render");
        let half_rgba = downsample_rgba(&rgba, w, h);
        let half_settings = DofSettings {
            scale: 0.5,
            ..full_settings
        };
        let half = run(&half_rgba, w / 2, h / 2, None, half_settings).expect("render");
        let full_small = downsample_rgba(&full, w, h);

        let mut sum = 0_u64;
        let mut count = 0_u64;
        for (a, b) in full_small.iter().zip(half.iter()) {
            sum += (*a as i32 - *b as i32).unsigned_abs() as u64;
            count += 1;
        }
        let mean = sum as f64 / count as f64;
        assert!(mean < 6.0, "mean abs diff {mean}");
    }

    #[test]
    fn cancel_returns_none() {
        let rgba = solid(8, 8, [255, 255, 255, 255]);
        let image = DofImage {
            width: 8,
            height: 8,
            rgba: &rgba,
        };
        let cancel = AtomicBool::new(true);
        let result = CpuBackend
            .render(&image, None, &DofSettings::default(), &cancel)
            .expect("no error");
        assert!(result.is_none());
    }

    #[test]
    fn alpha_is_preserved() {
        let w = 16;
        let h = 16;
        let transparent = solid(w, h, [0, 0, 0, 0]);
        let settings = DofSettings {
            size: 8.0,
            ..DofSettings::default()
        };
        let out = run(&transparent, w, h, None, settings).expect("render");
        assert!(out.chunks(4).all(|p| p.iter().all(|v| *v == 0)));

        let semi = solid(w, h, [200, 100, 50, 128]);
        let out = run(&semi, w, h, None, settings).expect("render");
        for p in out.chunks(4) {
            assert!((p[0] as i32 - 200).abs() <= 1);
            assert!((p[1] as i32 - 100).abs() <= 1);
            assert!((p[2] as i32 - 50).abs() <= 1);
            assert!((p[3] as i32 - 128).abs() <= 1);
        }
    }

    #[test]
    fn odd_dimensions_and_mismatched_depth_do_not_panic() {
        for (w, h) in [(1, 1), (3, 5), (17, 9)] {
            let rgba = solid(w, h, [80, 120, 160, 255]);
            let depth = depth_map(2, 3, 180);
            let settings = DofSettings {
                focus: 0.3,
                range: 0.0,
                size: 6.0,
                ..DofSettings::default()
            };
            let out = run(&rgba, w, h, Some((&depth, 2, 3)), settings).expect("render");
            assert_eq!(out.len(), w * h * 4);
        }
    }

    #[test]
    fn invalid_image_is_rejected() {
        let image = DofImage {
            width: 4,
            height: 4,
            rgba: &[0, 0, 0, 255],
        };
        let cancel = AtomicBool::new(false);
        let err = CpuBackend
            .render(&image, None, &DofSettings::default(), &cancel)
            .expect_err("should fail");
        assert!(matches!(err, DofError::InvalidImage(_)));

        let empty = DofImage {
            width: 0,
            height: 0,
            rgba: &[],
        };
        assert!(
            CpuBackend
                .render(&empty, None, &DofSettings::default(), &cancel)
                .is_err()
        );
    }

    #[test]
    fn linear_and_direct_light_differ() {
        let w = 32;
        let h = 16;
        let mut rgba = solid(w, h, [0, 0, 0, 255]);
        for y in 0..h {
            for x in 16..32 {
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let settings = DofSettings {
            size: 6.0,
            ..DofSettings::default()
        };
        let linear = run(&rgba, w, h, None, settings).expect("render");
        let direct = run(
            &rgba,
            w,
            h,
            None,
            DofSettings {
                linear_light: false,
                ..settings
            },
        )
        .expect("render");
        let mid_linear = at(&linear, w, 15, 8)[0] as i32;
        let mid_direct = at(&direct, w, 15, 8)[0] as i32;
        assert!(
            mid_linear > mid_direct + 10,
            "linear {mid_linear} direct {mid_direct}"
        );
    }

    #[test]
    fn sanitize_handles_non_finite_settings() {
        let w = 8;
        let h = 8;
        let rgba = solid(w, h, [10, 20, 30, 255]);
        let settings = DofSettings {
            focus: f32::NAN,
            range: f32::INFINITY,
            size: f32::NAN,
            max_size: Some(f32::NAN),
            scale: 0.0,
            ..DofSettings::default()
        };
        let out = run(&rgba, w, h, None, settings).expect("render");
        assert_eq!(out.len(), w * h * 4);
    }

    /// Behind a blurred foreground edge, a sharp object must only be extended
    /// where it actually borders the edge, not past its own top and bottom.
    #[test]
    fn hidden_fill_does_not_ghost_past_object_edges() {
        let (w, h) = (64, 64);
        let mut rgba = solid(w, h, [0, 0, 0, 255]);
        let mut depth = depth_map(w, h, 255);
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                if (40..50).contains(&x) {
                    rgba[i..i + 4].copy_from_slice(&[0, 255, 0, 255]);
                    depth[i..i + 4].copy_from_slice(&[13, 13, 13, 255]);
                } else if (10..40).contains(&x) && (24..40).contains(&y) {
                    rgba[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
                    depth[i..i + 4].copy_from_slice(&[128, 128, 128, 255]);
                }
            }
        }
        let settings = DofSettings {
            focus: 128.0 / 255.0,
            size: 12.0,
            max_size: Some(12.0),
            ..DofSettings::default()
        };
        let out = run(&rgba, w, h, Some((&depth, w, h)), settings).expect("render");
        // Beside the object, the object continues under the soft bar edge.
        assert!(
            at(&out, w, 42, 32)[0] > 20,
            "object hidden: {:?}",
            at(&out, w, 42, 32)
        );
        // Above and below it, only background and bar show through.
        for (x, y) in [(42, 14), (42, 50), (38, 12)] {
            let p = at(&out, w, x, y);
            assert!(p[0] <= 3, "object ghost at ({x},{y}): {p:?}");
        }
    }
}
