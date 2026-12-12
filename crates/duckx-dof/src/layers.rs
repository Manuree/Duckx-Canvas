//! The layered CPU depth-of-field composite.
//!
//! The circle-of-confusion field is split into a sharp focus layer, a stack of
//! far layers (behind the focus plane) and a stack of near layers (in front).
//! Each pixel is shared between the two layers whose radii bracket its CoC, so
//! the layer weights always add up to the pixel's alpha. Layers are blurred
//! with the shared aperture kernel and composited back to front with
//! premultiplied "over".
//!
//! Before a layer is blurred, a nearest-pixel fill paints the layer's own
//! colour underneath the nearer layers that will cover it. Without it, the holes the
//! nearer layers leave would blur into dark or transparent halos around them.
//! Every stage works on the layer's bounding rectangle only.

use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::Aperture;
use crate::DofSettings;
use crate::Quality;
use crate::disc::disc_blur;
use crate::image::Plane4;
use crate::nearest::{NO_SITE, nearest_sites};
use crate::pyramid::{dilate_mask, downsample, upsample};

/// Layer radii in buffer pixels for High quality. About 15 % apart above 8 px,
/// so mixing two neighbouring discs is indistinguishable from the exact size.
const RADII_HIGH: [f32; 17] = [
    0.0, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 11.0, 14.0, 18.0, 24.0, 32.0, 44.0, 60.0, 80.0, 104.0, 128.0,
];

/// Coarser radii for scaled previews.
const RADII_PREVIEW: [f32; 12] = [
    0.0, 1.0, 2.0, 4.0, 6.0, 10.0, 16.0, 24.0, 40.0, 64.0, 96.0, 128.0,
];

/// No layer pair for this pixel.
const NONE: u8 = u8::MAX;

/// Largest blur radius worked on at full resolution; bigger layers are
/// downsampled by a power of two first.
pub(crate) fn working_radius(quality: Quality) -> f32 {
    match quality {
        Quality::High => 16.0,
        Quality::Preview => 8.0,
    }
}

/// Half-open pixel rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub(crate) x0: usize,
    pub(crate) y0: usize,
    pub(crate) x1: usize,
    pub(crate) y1: usize,
}

impl Rect {
    fn expand(self, by: usize, w: usize, h: usize) -> Self {
        Self {
            x0: self.x0.saturating_sub(by),
            y0: self.y0.saturating_sub(by),
            x1: self.x1.saturating_add(by).min(w),
            y1: self.y1.saturating_add(by).min(h),
        }
    }

    pub(crate) fn width(self) -> usize {
        self.x1 - self.x0
    }

    pub(crate) fn height(self) -> usize {
        self.y1 - self.y0
    }

    fn union(self, other: Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }
}

/// The two layers a pixel contributes to and the share of the first.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Split {
    pub(crate) first: u8,
    pub(crate) second: u8,
    pub(crate) share: f32,
}

impl Split {
    fn weight(self, layer: u8, alpha: f32) -> f32 {
        if self.first == layer {
            alpha * self.share
        } else if self.second == layer {
            alpha * (1.0 - self.share)
        } else {
            0.0
        }
    }
}

/// One layer to blur and composite, in back-to-front order.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayerJob {
    /// Layer id as stored in [`Split`].
    pub(crate) id: u8,
    /// Disc radius in buffer pixels.
    pub(crate) radius: f32,
    /// Bounding rectangle of the layer's own pixels.
    pub(crate) own: Rect,
    /// Fill distance under nearer layers, if any nearer layer exists.
    pub(crate) fill: Option<usize>,
    /// Rectangle the layer is built, blurred and composited in.
    pub(crate) work: Rect,
}

/// The per-pixel layer split and the ordered layer jobs. Shared by the CPU
/// and GPU backends so both render exactly the same layers.
pub(crate) struct Schedule {
    pub(crate) splits: Vec<Split>,
    pub(crate) jobs: Vec<LayerJob>,
}

/// Uniform blur radius used when there is no depth map.
pub(crate) fn uniform_radius(settings: &DofSettings) -> f32 {
    let size_px = settings.size.clamp(0.0, 128.0) * settings.scale;
    let max_px = settings.max_size.unwrap_or(settings.size).clamp(0.0, 128.0) * settings.scale;
    size_px.min(max_px)
}

/// Power-of-two downsample factor for a blur of `radius`.
pub(crate) fn pyramid_factor(radius: f32, quality: Quality) -> usize {
    let limit = working_radius(quality);
    let mut f = 1_usize;
    while radius / f as f32 > limit && f < 1 << 20 {
        f *= 2;
    }
    f
}

/// Splits every pixel between layers and plans the layer jobs. Returns
/// `None` when no pixel needs any blur.
pub(crate) fn schedule(
    alpha: &[f32],
    coc: &[f32],
    w: usize,
    h: usize,
    settings: &DofSettings,
) -> Option<Schedule> {
    let radii: &[f32] = match settings.quality {
        Quality::High => &RADII_HIGH,
        Quality::Preview => &RADII_PREVIEW,
    };
    let max_abs = coc.iter().fold(0.0_f32, |m, c| m.max(c.abs()));
    let active_len = radii
        .iter()
        .position(|r| *r >= max_abs)
        .map_or(radii.len(), |i| i + 1);
    let k_count = active_len - 1;
    if k_count == 0 {
        return None;
    }
    let radii = &radii[..active_len];

    // Layer order, back to front: far k_count..1, focus, near 1..k_count.
    let layer_count = 2 * k_count + 1;
    let focus = k_count;
    let far = |k: usize| (k_count - k) as u8;
    let near = |k: usize| (k_count + k) as u8;
    let radius_of = |layer: usize| -> f32 {
        if layer < focus {
            radii[focus - layer]
        } else {
            radii[layer - focus]
        }
    };

    let splits: Vec<Split> = coc
        .par_iter()
        .map(|&c| {
            let abs = c.abs();
            let side = |k: usize| if c >= 0.0 { far(k) } else { near(k) };
            if abs < radii[1] {
                let share = (radii[1] - abs) / radii[1];
                Split {
                    first: focus as u8,
                    second: if share < 1.0 { side(1) } else { NONE },
                    share,
                }
            } else if abs >= radii[k_count] {
                Split {
                    first: side(k_count),
                    second: NONE,
                    share: 1.0,
                }
            } else {
                let mut k = 1;
                while k + 1 < k_count && abs >= radii[k + 1] {
                    k += 1;
                }
                let upper = radii[k + 1];
                Split {
                    first: side(k),
                    second: side(k + 1),
                    share: (upper - abs) / (upper - radii[k]),
                }
            }
        })
        .collect();

    let bounds = layer_bounds(&splits, alpha, w, layer_count);

    // Largest radius among populated layers in front of each layer.
    let mut nearer_radius = vec![None::<f32>; layer_count];
    let mut running: Option<f32> = None;
    for layer in (0..layer_count).rev() {
        nearer_radius[layer] = running;
        if bounds[layer].is_some() {
            running = Some(running.unwrap_or(0.0).max(radius_of(layer)));
        }
    }

    let jobs = (0..layer_count)
        .filter_map(|layer| {
            let own = bounds[layer]?;
            let radius = radius_of(layer);
            let fill = nearer_radius[layer].map(|nr| (radius.max(nr) + 1.0).ceil() as usize);
            let fill_rect = own.expand(fill.unwrap_or(0), w, h);
            let work = fill_rect.expand(radius.ceil() as usize + 2, w, h);
            Some(LayerJob {
                id: layer as u8,
                radius,
                own,
                fill,
                work,
            })
        })
        .collect();

    Some(Schedule { splits, jobs })
}

/// Renders decoded premultiplied colour and a signed CoC field.
///
/// When `has_depth` is false the CoC values are ignored and a single uniform
/// layer of radius `min(size, max_size)` is used instead.
pub(crate) fn render_layers(
    col: &[[f32; 4]],
    coc: &[f32],
    w: usize,
    h: usize,
    settings: &DofSettings,
    has_depth: bool,
    cancel: &AtomicBool,
) -> Option<Plane4> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if w == 0 || h == 0 {
        return Some(Plane4::new(w, h));
    }
    let image = Plane4 {
        w,
        h,
        px: col.to_vec(),
    };

    if !has_depth {
        return blur_plane(
            &image,
            uniform_radius(settings),
            settings.quality,
            settings.aperture,
            cancel,
        );
    }

    let alpha: Vec<f32> = col.par_iter().map(|p| p[3]).collect();
    let Some(Schedule { splits, jobs }) = schedule(&alpha, coc, w, h, settings) else {
        return Some(image);
    };

    // Weight of the layers not composited yet, per pixel.
    let mut remaining = alpha;
    let mut acc = Plane4::new(w, h);

    for job in &jobs {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let LayerJob {
            id,
            radius,
            own,
            fill,
            work,
        } = *job;

        // What is left in `remaining` after this layer is what covers it.
        for y in own.y0..own.y1 {
            let row = y * w;
            for x in own.x0..own.x1 {
                let p = row + x;
                remaining[p] -= splits[p].weight(id, col[p][3]);
            }
        }

        let mut plane = layer_plane(&splits, col, w, id, work);
        if let Some(distance) = fill {
            fill_under_nearer(&mut plane, &splits, col, &remaining, w, id, work, distance);
        }

        let blurred = blur_plane(&plane, radius, settings.quality, settings.aperture, cancel)?;
        composite(&mut acc, &blurred, work);
    }

    Some(acc)
}

/// Bounding rectangle of every layer that has any weight.
fn layer_bounds(splits: &[Split], alpha: &[f32], w: usize, layers: usize) -> Vec<Option<Rect>> {
    splits
        .par_chunks(w)
        .zip(alpha.par_chunks(w))
        .enumerate()
        .fold(
            || vec![None::<Rect>; layers],
            |mut acc, (y, (split_row, col_row))| {
                for (x, (split, px)) in split_row.iter().zip(col_row).enumerate() {
                    if *px <= 0.0 {
                        continue;
                    }
                    let one = Rect {
                        x0: x,
                        y0: y,
                        x1: x + 1,
                        y1: y + 1,
                    };
                    for (layer, weight) in [
                        (split.first, split.share),
                        (split.second, 1.0 - split.share),
                    ] {
                        if layer != NONE && weight > 0.0 {
                            let slot = &mut acc[layer as usize];
                            *slot = Some(slot.map_or(one, |r| r.union(one)));
                        }
                    }
                }
                acc
            },
        )
        .reduce(
            || vec![None::<Rect>; layers],
            |a, b| {
                a.into_iter()
                    .zip(b)
                    .map(|pair| match pair {
                        (Some(l), Some(r)) => Some(l.union(r)),
                        (l, r) => l.or(r),
                    })
                    .collect()
            },
        )
}

/// The layer's own pixels inside `work`: premultiplied colour scaled to the
/// layer's share of the pixel.
fn layer_plane(splits: &[Split], col: &[[f32; 4]], w: usize, id: u8, work: Rect) -> Plane4 {
    let mut plane = Plane4::new(work.width(), work.height());
    let pw = plane.w;
    plane
        .px
        .par_chunks_mut(pw)
        .enumerate()
        .for_each(|(row, dst)| {
            let src = (work.y0 + row) * w + work.x0;
            for (x, out) in dst.iter_mut().enumerate() {
                let p = src + x;
                let a = col[p][3];
                if a <= 0.0 {
                    continue;
                }
                let weight = splits[p].weight(id, a);
                if weight > 0.0 {
                    let k = weight / a;
                    *out = [col[p][0] * k, col[p][1] * k, col[p][2] * k, weight];
                }
            }
        });
    plane
}

/// Extends the layer underneath nearer layers, within `distance` of its own
/// pixels.
///
/// A hidden pixel takes its colour and its share from the nearest visible
/// pixel at or behind this layer. If that pixel belongs to this layer, the
/// layer is extended there; if it belongs to a layer further back, that layer
/// was already extended and this one stays empty. So above a sharp object that
/// ends beside a blurred foreground the background shows through, and the
/// back-most layer always fills what it borders, leaving no hole.
#[allow(clippy::too_many_arguments)]
fn fill_under_nearer(
    plane: &mut Plane4,
    splits: &[Split],
    col: &[[f32; 4]],
    remaining: &[f32],
    w: usize,
    id: u8,
    work: Rect,
    distance: usize,
) {
    let pw = plane.w;
    let ph = plane.h;
    let own: Vec<bool> = plane.px.iter().map(|px| px[3] > 0.0).collect();
    let region = dilate_mask(&own, pw, ph, distance);
    // Visible content at or behind this layer.
    let behind = |p: usize| (col[p][3] - remaining[p]).max(0.0);
    let sites: Vec<bool> = (0..pw * ph)
        .map(|q| behind((work.y0 + q / pw) * w + work.x0 + q % pw) > 0.0)
        .collect();
    let nearest = nearest_sites(&sites, pw, ph);
    plane
        .px
        .par_chunks_mut(pw)
        .zip(region.par_chunks(pw))
        .zip(nearest.par_chunks(pw))
        .enumerate()
        .for_each(|(row, ((dst, inside), near))| {
            let src = (work.y0 + row) * w + work.x0;
            for x in 0..pw {
                let cover = remaining[src + x];
                if !inside[x] || cover <= 0.0 || near[x] == NO_SITE {
                    continue;
                }
                let q = near[x] as usize;
                let gq = (work.y0 + q / pw) * w + work.x0 + q % pw;
                let a = col[gq][3];
                let share = (splits[gq].weight(id, a) / behind(gq)).clamp(0.0, 1.0);
                if share <= 0.0 || a <= 0.0 {
                    continue;
                }
                let k = cover * share / a;
                let px = &mut dst[x];
                px[0] += col[gq][0] * k;
                px[1] += col[gq][1] * k;
                px[2] += col[gq][2] * k;
                px[3] += cover * share;
            }
        });
}

/// Premultiplied "over" of `layer` (covering `work`) onto `acc`.
fn composite(acc: &mut Plane4, layer: &Plane4, work: Rect) {
    let w = acc.w;
    let lw = layer.w;
    acc.px
        .par_chunks_mut(w)
        .skip(work.y0)
        .take(work.height())
        .zip(layer.px.par_chunks(lw))
        .for_each(|(dst_row, src_row)| {
            for (d, s) in dst_row[work.x0..work.x1].iter_mut().zip(src_row) {
                let keep = 1.0 - s[3];
                for c in 0..4 {
                    d[c] = d[c] * keep + s[c];
                }
            }
        });
}

/// Aperture blur with the pyramid for large radii. A crop that is not on the
/// image edge must have at least `radius + 2` zero pixels of margin.
fn blur_plane(
    src: &Plane4,
    radius: f32,
    quality: Quality,
    aperture: Aperture,
    cancel: &AtomicBool,
) -> Option<Plane4> {
    if radius <= 0.0 || src.is_empty() {
        return Some(src.clone());
    }
    let f = pyramid_factor(radius, quality);
    if f == 1 {
        return disc_blur(src, radius, aperture, cancel);
    }
    let small = downsample(src, f);
    let small_blur = disc_blur(&small, radius / f as f32, aperture, cancel)?;
    Some(upsample(&small_blur, f, src.w, src.h))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::render_layers;
    use crate::DofSettings;

    #[test]
    fn uniform_colour_is_preserved_with_depth() {
        let (w, h) = (24, 18);
        let col = vec![[0.3, 0.6, 0.2, 1.0]; w * h];
        let mut coc = vec![4.0_f32; w * h];
        coc[0] = -3.0;
        let cancel = AtomicBool::new(false);
        let settings = DofSettings::default();
        let out = render_layers(&col, &coc, w, h, &settings, true, &cancel).expect("render");
        for p in &out.px {
            assert!((p[0] - 0.3).abs() < 1e-4);
            assert!((p[1] - 0.6).abs() < 1e-4);
            assert!((p[2] - 0.2).abs() < 1e-4);
            assert!((p[3] - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn cancel_returns_none() {
        let col = vec![[0.0, 0.0, 0.0, 1.0]; 4];
        let coc = vec![1.0; 4];
        let cancel = AtomicBool::new(true);
        let settings = DofSettings::default();
        assert!(render_layers(&col, &coc, 2, 2, &settings, true, &cancel).is_none());
    }
}
