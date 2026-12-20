//! Pixel evaluator for [`duckx_core::NodeKind::Tile`].
//!
//! Supports:
//! - [`TileSizeMode::Expand`]: repeats the image at `columns × rows` full size (capped at [`TILE_MAX_EDGE`]).
//! - [`TileSizeMode::KeepSize`]: fits `columns × rows` repeats inside the original dimensions.
//! - Alternating `mirror_x` / `mirror_y` flips on odd columns/rows.
//! - Brick/stagger `offset_x` (applied to odd rows) and `offset_y` (applied to odd columns) with seamless wrapping.
//! - Exact row-wise fast path for unscaled integer Expand blits, plus prefiltered premultiplied bilinear resampling.
//! - Extra custom alpha channels (`extra_channels`) tiled alongside RGBA.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::{TILE_COUNT_MAX, TILE_COUNT_MIN, TILE_MAX_EDGE, TileSizeMode, tile_output_size};
use image::imageops::FilterType;
use image::{GrayImage, imageops};

use crate::decode::{DecodedImage, ExtraChannel};

const STRIP_ROWS: u32 = 64;

#[derive(Clone, Copy, Debug)]
pub(crate) struct TileArgs {
    pub size_mode: TileSizeMode,
    pub columns: u32,
    pub rows: u32,
    pub mirror_x: bool,
    pub mirror_y: bool,
    pub offset_x: f32,
    pub offset_y: f32,
}

fn sanitize_offset(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

pub(crate) fn apply_tile(
    src: &DecodedImage,
    args: TileArgs,
    full_src_dims: (u32, u32),
    target_dims: (u32, u32),
    cancel: &AtomicBool,
) -> Result<Option<DecodedImage>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let cols = args.columns.clamp(TILE_COUNT_MIN, TILE_COUNT_MAX);
    let rows = args.rows.clamp(TILE_COUNT_MIN, TILE_COUNT_MAX);
    let offset_x = sanitize_offset(args.offset_x);
    let offset_y = sanitize_offset(args.offset_y);

    // Validate full-resolution output bounds first so oversized Expand graphs fail fast even in preview.
    let (full_out_w, full_out_h) = tile_output_size(
        full_src_dims.0,
        full_src_dims.1,
        cols,
        rows,
        args.size_mode,
    )?;

    let out_w = target_dims.0.max(1);
    let out_h = target_dims.1.max(1);
    if out_w > TILE_MAX_EDGE || out_h > TILE_MAX_EDGE {
        return Err(format!(
            "Tile output {full_out_w}×{full_out_h} exceeds the {TILE_MAX_EDGE}px maximum edge"
        ));
    }

    let src_w = src.width.max(1);
    let src_h = src.height.max(1);
    let no_mirror = !args.mirror_x && !args.mirror_y;
    let no_offset = offset_x.abs() <= 1e-5 && offset_y.abs() <= 1e-5;

    if u64::from(out_w) == u64::from(src_w) * u64::from(cols)
        && u64::from(out_h) == u64::from(src_h) * u64::from(rows)
    {
        if cols == 1 && rows == 1 && no_mirror && no_offset {
            return Ok(Some(DecodedImage {
                width: src.width,
                height: src.height,
                rgba: Arc::clone(&src.rgba),
                extra_channels: src.extra_channels.clone(),
            }));
        }
        if no_mirror && no_offset {
            return Ok(tile_exact_plain(src, cols, rows, out_w, out_h, cancel));
        }
        return Ok(tile_exact_mapped(
            src,
            out_w,
            out_h,
            args.mirror_x,
            args.mirror_y,
            offset_x,
            offset_y,
            cancel,
        ));
    }

    Ok(tile_resampled(
        src,
        cols,
        rows,
        out_w,
        out_h,
        args.mirror_x,
        args.mirror_y,
        offset_x,
        offset_y,
        cancel,
    ))
}

fn tile_exact_plain(
    src: &DecodedImage,
    cols: u32,
    rows: u32,
    out_w: u32,
    out_h: u32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let sw = src.width as usize;
    let sh = src.height as usize;
    let ow = out_w as usize;
    let src_row_bytes = sw * 4;
    let mut dst = vec![0u8; ow * out_h as usize * 4];

    let mut y = 0u32;
    while y < out_h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(out_h);
        for row in y..y_end {
            let sy = row as usize % sh;
            let src_start = sy * src_row_bytes;
            let src_slice = &src.rgba[src_start..src_start + src_row_bytes];
            let dst_row_start = row as usize * ow * 4;
            for c in 0..cols as usize {
                let d_start = dst_row_start + c * src_row_bytes;
                dst[d_start..d_start + src_row_bytes].copy_from_slice(src_slice);
            }
        }
        y = y_end;
    }

    let mut extra_channels = Vec::with_capacity(src.extra_channels.len());
    let _ = rows;
    for ch in &src.extra_channels {
        let mut ch_dst = vec![0u8; ow * out_h as usize];
        let mut y = 0u32;
        while y < out_h {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let y_end = (y + STRIP_ROWS).min(out_h);
            for row in y..y_end {
                let sy = row as usize % sh;
                let s_start = sy * sw;
                if s_start + sw > ch.data.len() {
                    continue;
                }
                let src_slice = &ch.data[s_start..s_start + sw];
                let d_row_start = row as usize * ow;
                for c in 0..cols as usize {
                    let d_start = d_row_start + c * sw;
                    ch_dst[d_start..d_start + sw].copy_from_slice(src_slice);
                }
            }
            y = y_end;
        }
        extra_channels.push(ExtraChannel {
            name: ch.name.clone(),
            data: Arc::<[u8]>::from(ch_dst),
        });
    }

    Some(DecodedImage {
        width: out_w,
        height: out_h,
        rgba: Arc::<[u8]>::from(dst),
        extra_channels,
    })
}

#[allow(clippy::too_many_arguments)]
fn tile_exact_mapped(
    src: &DecodedImage,
    out_w: u32,
    out_h: u32,
    mirror_x: bool,
    mirror_y: bool,
    offset_x: f32,
    offset_y: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let sw = src.width;
    let sh = src.height;
    let sw_i = i64::from(sw);
    let sh_i = i64::from(sh);
    let ow = out_w as usize;
    let oh = out_h as usize;
    let shift_x_odd = (offset_x * sw as f32).round() as i64;
    let shift_y_odd = (offset_y * sh as f32).round() as i64;

    let mut dst = vec![0u8; ow * oh * 4];
    let mut extra_dst: Vec<Vec<u8>> = src
        .extra_channels
        .iter()
        .map(|_| vec![0u8; ow * oh])
        .collect();

    let mut y = 0u32;
    while y < out_h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(out_h);
        for row in y..y_end {
            let raw_ty = row / sh;
            let shift_x = if raw_ty & 1 == 1 { shift_x_odd } else { 0 };
            let dst_row = row as usize * ow;
            for x in 0..out_w {
                let x_shifted = i64::from(x) - shift_x;
                let tx = x_shifted.div_euclid(sw_i);
                let mut lx = x_shifted.rem_euclid(sw_i) as u32;
                let shift_y = if tx.rem_euclid(2) == 1 {
                    shift_y_odd
                } else {
                    0
                };
                let y_shifted = i64::from(row) - shift_y;
                let ty = y_shifted.div_euclid(sh_i);
                let mut ly = y_shifted.rem_euclid(sh_i) as u32;
                if mirror_x && tx.rem_euclid(2) == 1 {
                    lx = sw - 1 - lx;
                }
                if mirror_y && ty.rem_euclid(2) == 1 {
                    ly = sh - 1 - ly;
                }
                let src_idx = ly as usize * sw as usize + lx as usize;
                let dst_idx = dst_row + x as usize;
                let s4 = src_idx * 4;
                let d4 = dst_idx * 4;
                dst[d4..d4 + 4].copy_from_slice(&src.rgba[s4..s4 + 4]);
                for (ch_idx, ch) in src.extra_channels.iter().enumerate() {
                    if src_idx < ch.data.len() {
                        extra_dst[ch_idx][dst_idx] = ch.data[src_idx];
                    }
                }
            }
        }
        y = y_end;
    }

    let extra_channels = src
        .extra_channels
        .iter()
        .zip(extra_dst)
        .map(|(ch, buf)| ExtraChannel {
            name: ch.name.clone(),
            data: Arc::<[u8]>::from(buf),
        })
        .collect();

    Some(DecodedImage {
        width: out_w,
        height: out_h,
        rgba: Arc::<[u8]>::from(dst),
        extra_channels,
    })
}

#[allow(clippy::too_many_arguments)]
fn tile_resampled(
    src: &DecodedImage,
    cols: u32,
    rows: u32,
    out_w: u32,
    out_h: u32,
    mirror_x: bool,
    mirror_y: bool,
    offset_x: f32,
    offset_y: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let tile_w = ((out_w as f32 / cols as f32).ceil() as u32).clamp(1, src.width.max(1));
    let tile_h = ((out_h as f32 / rows as f32).ceil() as u32).clamp(1, src.height.max(1));

    let prefiltered_rgba: Arc<[u8]>;
    let (tw, th, tile_rgba): (u32, u32, &[u8]) =
        if tile_w < src.width || tile_h < src.height {
            if let Some(resized) = crate::alpha::resize_rgba_premultiplied(
                &src.rgba,
                src.width,
                src.height,
                tile_w,
                tile_h,
                FilterType::Triangle,
            ) {
                prefiltered_rgba = Arc::<[u8]>::from(resized);
                (tile_w, tile_h, prefiltered_rgba.as_ref())
            } else {
                (src.width, src.height, src.rgba.as_ref())
            }
        } else {
            (src.width, src.height, src.rgba.as_ref())
        };

    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let mut tile_extras: Vec<(String, Vec<u8>)> = Vec::with_capacity(src.extra_channels.len());
    for ch in &src.extra_channels {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let plane = if (tw < src.width || th < src.height)
            && let Some(gray) = GrayImage::from_raw(src.width, src.height, ch.data.to_vec())
        {
            imageops::resize(&gray, tw, th, FilterType::Triangle).into_raw()
        } else {
            ch.data.to_vec()
        };
        tile_extras.push((ch.name.clone(), plane));
    }

    let ow = out_w as usize;
    let oh = out_h as usize;
    let mut dst = vec![0u8; ow * oh * 4];
    let mut extra_dst: Vec<Vec<u8>> = tile_extras.iter().map(|_| vec![0u8; ow * oh]).collect();

    let tw_f = tw as f32;
    let th_f = th as f32;
    let tw_i = i32::try_from(tw).unwrap_or(1).max(1);
    let th_i = i32::try_from(th).unwrap_or(1).max(1);
    let cols_f = cols as f32;
    let rows_f = rows as f32;
    let ow_f = out_w as f32;
    let oh_f = out_h as f32;

    let mut y = 0u32;
    while y < out_h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(out_h);
        for row in y..y_end {
            let gy = ((row as f32 + 0.5) / oh_f) * rows_f;
            let raw_ty = gy.floor() as i64;
            let odd_row = raw_ty.rem_euclid(2) == 1;
            let dst_row = row as usize * ow;

            for x in 0..out_w {
                let gx = ((x as f32 + 0.5) / ow_f) * cols_f;
                let gx_s = if odd_row { gx - offset_x } else { gx };
                let tx = gx_s.floor() as i64;
                let mut u = gx_s - tx as f32;

                let gy_s = if tx.rem_euclid(2) == 1 {
                    gy - offset_y
                } else {
                    gy
                };
                let ty = gy_s.floor() as i64;
                let mut v = gy_s - ty as f32;

                if mirror_x && tx.rem_euclid(2) == 1 {
                    u = 1.0 - u;
                }
                if mirror_y && ty.rem_euclid(2) == 1 {
                    v = 1.0 - v;
                }

                let sx = u * tw_f - 0.5;
                let sy = v * th_f - 0.5;
                let x0 = sx.floor() as i32;
                let y0 = sy.floor() as i32;
                let fx = sx - x0 as f32;
                let fy = sy - y0 as f32;

                let ix0 = index_axis(x0, tw_i, mirror_x);
                let ix1 = index_axis(x0 + 1, tw_i, mirror_x);
                let iy0 = index_axis(y0, th_i, mirror_y);
                let iy1 = index_axis(y0 + 1, th_i, mirror_y);

                let w00 = (1.0 - fx) * (1.0 - fy);
                let w10 = fx * (1.0 - fy);
                let w01 = (1.0 - fx) * fy;
                let w11 = fx * fy;

                let idx00 = iy0 * tw as usize + ix0;
                let idx10 = iy0 * tw as usize + ix1;
                let idx01 = iy1 * tw as usize + ix0;
                let idx11 = iy1 * tw as usize + ix1;

                let px = sample_premul_bilinear(tile_rgba, idx00, idx10, idx01, idx11, w00, w10, w01, w11);
                let dst_idx = dst_row + x as usize;
                let d4 = dst_idx * 4;
                dst[d4..d4 + 4].copy_from_slice(&px);

                for (ch_idx, (_, plane)) in tile_extras.iter().enumerate() {
                    let s00 = plane.get(idx00).copied().unwrap_or(0) as f32;
                    let s10 = plane.get(idx10).copied().unwrap_or(0) as f32;
                    let s01 = plane.get(idx01).copied().unwrap_or(0) as f32;
                    let s11 = plane.get(idx11).copied().unwrap_or(0) as f32;
                    let val = s00 * w00 + s10 * w10 + s01 * w01 + s11 * w11;
                    extra_dst[ch_idx][dst_idx] = val.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        y = y_end;
    }

    let extra_channels = tile_extras
        .into_iter()
        .zip(extra_dst)
        .map(|((name, _), buf)| ExtraChannel {
            name,
            data: Arc::<[u8]>::from(buf),
        })
        .collect();

    Some(DecodedImage {
        width: out_w,
        height: out_h,
        rgba: Arc::<[u8]>::from(dst),
        extra_channels,
    })
}

fn index_axis(i: i32, len: i32, clamp: bool) -> usize {
    if clamp {
        i.clamp(0, len - 1) as usize
    } else {
        i.rem_euclid(len) as usize
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_premul_bilinear(
    rgba: &[u8],
    i00: usize,
    i10: usize,
    i01: usize,
    i11: usize,
    w00: f32,
    w10: f32,
    w01: f32,
    w11: f32,
) -> [u8; 4] {
    let fetch = |idx: usize| -> [f32; 4] {
        let o = idx * 4;
        let a = rgba[o + 3] as f32 / 255.0;
        [
            rgba[o] as f32 * a,
            rgba[o + 1] as f32 * a,
            rgba[o + 2] as f32 * a,
            a,
        ]
    };
    let p00 = fetch(i00);
    let p10 = fetch(i10);
    let p01 = fetch(i01);
    let p11 = fetch(i11);
    let a = p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11;
    if a <= 1.0 / 512.0 {
        return [0, 0, 0, 0];
    }
    let inv_a = 1.0 / a;
    let r = (p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11) * inv_a;
    let g = (p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11) * inv_a;
    let b = (p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11) * inv_a;
    [
        r.round().clamp(0.0, 255.0) as u8,
        g.round().clamp(0.0, 255.0) as u8,
        b.round().clamp(0.0, 255.0) as u8,
        (a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node_eval::{EvalResolution, NodeEvalSnapshot, eval_snapshot_blocking};
    use duckx_core::{
        Document, NodeKind, NodeParams, NodePayload, NoiseParams, PreviewResolution, SocketKey,
        Transform2D,
    };

    fn pattern_image(w: u32, h: u32) -> DecodedImage {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let mut extra = vec![0u8; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) as usize;
                let o = idx * 4;
                rgba[o] = (x * 63 % 256) as u8;
                rgba[o + 1] = (y * 63 % 256) as u8;
                rgba[o + 2] = ((x + y) * 31 % 256) as u8;
                rgba[o + 3] = 255;
                extra[idx] = ((x * 17 + y * 29) % 256) as u8;
            }
        }
        DecodedImage {
            width: w,
            height: h,
            rgba: Arc::<[u8]>::from(rgba),
            extra_channels: vec![ExtraChannel {
                name: "Mask".to_string(),
                data: Arc::<[u8]>::from(extra),
            }],
        }
    }

    fn px_at(img: &DecodedImage, x: u32, y: u32) -> [u8; 4] {
        let o = (y * img.width + x) as usize * 4;
        [img.rgba[o], img.rgba[o + 1], img.rgba[o + 2], img.rgba[o + 3]]
    }

    #[test]
    fn expand_5x5_tiles_exact_pixels_and_extra_channels() {
        let src = pattern_image(128, 128);
        let cancel = AtomicBool::new(false);
        let out = apply_tile(
            &src,
            TileArgs {
                size_mode: TileSizeMode::Expand,
                columns: 5,
                rows: 5,
                mirror_x: false,
                mirror_y: false,
                offset_x: 0.0,
                offset_y: 0.0,
            },
            (128, 128),
            (640, 640),
            &cancel,
        )
        .unwrap()
        .unwrap();
        assert_eq!((out.width, out.height), (640, 640));
        assert_eq!(out.extra_channels.len(), 1);
        for ty in 0..5 {
            for tx in 0..5 {
                let sample = px_at(&out, tx * 128 + 13, ty * 128 + 27);
                assert_eq!(sample, px_at(&src, 13, 27));
                let s_idx = (27 * 128 + 13) as usize;
                let d_idx = ((ty * 128 + 27) * 640 + (tx * 128 + 13)) as usize;
                assert_eq!(out.extra_channels[0].data[d_idx], src.extra_channels[0].data[s_idx]);
            }
        }
    }

    #[test]
    fn mirror_x_and_y_flip_odd_tiles() {
        let src = pattern_image(4, 4);
        let cancel = AtomicBool::new(false);
        let out = apply_tile(
            &src,
            TileArgs {
                size_mode: TileSizeMode::Expand,
                columns: 2,
                rows: 2,
                mirror_x: true,
                mirror_y: true,
                offset_x: 0.0,
                offset_y: 0.0,
            },
            (4, 4),
            (8, 8),
            &cancel,
        )
        .unwrap()
        .unwrap();
        // Top-left (0,0) unflipped
        assert_eq!(px_at(&out, 0, 0), px_at(&src, 0, 0));
        // Top-right (1,0) flipped X
        assert_eq!(px_at(&out, 4, 0), px_at(&src, 3, 0));
        // Bottom-left (0,1) flipped Y
        assert_eq!(px_at(&out, 0, 4), px_at(&src, 0, 3));
        // Bottom-right (1,1) flipped both
        assert_eq!(px_at(&out, 4, 4), px_at(&src, 3, 3));
    }

    #[test]
    fn brick_offset_shifts_odd_rows() {
        let src = pattern_image(4, 4);
        let cancel = AtomicBool::new(false);
        let out = apply_tile(
            &src,
            TileArgs {
                size_mode: TileSizeMode::Expand,
                columns: 2,
                rows: 2,
                mirror_x: false,
                mirror_y: false,
                offset_x: 0.5,
                offset_y: 0.0,
            },
            (4, 4),
            (8, 8),
            &cancel,
        )
        .unwrap()
        .unwrap();
        // Row 0 unshifted
        assert_eq!(px_at(&out, 0, 0), px_at(&src, 0, 0));
        // Row 1 (y=4) shifted right by 2px so x=2 samples src x=0, and x=0 wraps to src x=2
        assert_eq!(px_at(&out, 2, 4), px_at(&src, 0, 0));
        assert_eq!(px_at(&out, 0, 4), px_at(&src, 2, 0));
    }

    #[test]
    fn keep_size_preserves_dimensions_and_resamples() {
        let src = pattern_image(64, 64);
        let cancel = AtomicBool::new(false);
        let out = apply_tile(
            &src,
            TileArgs {
                size_mode: TileSizeMode::KeepSize,
                columns: 4,
                rows: 4,
                mirror_x: false,
                mirror_y: false,
                offset_x: 0.0,
                offset_y: 0.0,
            },
            (64, 64),
            (64, 64),
            &cancel,
        )
        .unwrap()
        .unwrap();
        assert_eq!((out.width, out.height), (64, 64));
        assert_eq!(out.extra_channels.len(), 1);
        assert_eq!(out.extra_channels[0].data.len(), 64 * 64);
    }

    #[test]
    fn rejects_expand_above_max_edge_even_in_preview() {
        let src = pattern_image(64, 64);
        let cancel = AtomicBool::new(false);
        let err = apply_tile(
            &src,
            TileArgs {
                size_mode: TileSizeMode::Expand,
                columns: 5,
                rows: 1,
                mirror_x: false,
                mirror_y: false,
                offset_x: 0.0,
                offset_y: 0.0,
            },
            (4096, 4096),
            (512, 512),
            &cancel,
        )
        .unwrap_err();
        assert!(err.contains("16384"));
    }

    #[test]
    fn cancellation_returns_none() {
        let src = pattern_image(32, 32);
        let cancel = AtomicBool::new(true);
        let out = apply_tile(
            &src,
            TileArgs {
                size_mode: TileSizeMode::Expand,
                columns: 3,
                rows: 3,
                mirror_x: false,
                mirror_y: false,
                offset_x: 0.0,
                offset_y: 0.0,
            },
            (32, 32),
            (96, 96),
            &cancel,
        )
        .unwrap();
        assert!(out.is_none());
    }

    #[test]
    fn noise_to_tile_5x5_evaluates_full_and_preview_resolutions() {
        let mut doc = Document::new();
        let noise_id = doc
            .add_node(
                "Noise",
                NodePayload::from_params(
                    NodeParams::Noise(NoiseParams {
                        width: 128,
                        height: 128,
                        tileable: true,
                        ..NoiseParams::default()
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let tile_id = doc
            .add_node(
                "Tile",
                NodePayload::from_params(
                    NodeParams::Tile {
                        size_mode: TileSizeMode::Expand,
                        columns: 5,
                        rows: 5,
                        mirror_x: false,
                        mirror_y: false,
                        offset_x: 0.0,
                        offset_y: 0.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out_id = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(noise_id, SocketKey::IMAGE, tile_id, SocketKey::IMAGE)
            .unwrap();
        doc.connect(tile_id, SocketKey::IMAGE, out_id, SocketKey::IMAGE)
            .unwrap();

        let full_snap =
            NodeEvalSnapshot::capture(&doc, out_id, EvalResolution::Full, None, |_| None).unwrap();
        let full = eval_snapshot_blocking(&full_snap, None).unwrap();
        assert_eq!((full.width, full.height), (640, 640));

        let pct_snap = NodeEvalSnapshot::capture(
            &doc,
            out_id,
            EvalResolution::Preview(PreviewResolution::Percent(50)),
            None,
            |_| None,
        )
        .unwrap();
        let pct = eval_snapshot_blocking(&pct_snap, None).unwrap();
        assert_eq!((pct.width, pct.height), (320, 320));

        let edge_snap = NodeEvalSnapshot::capture(
            &doc,
            out_id,
            EvalResolution::Preview(PreviewResolution::LongEdge(512)),
            None,
            |_| None,
        )
        .unwrap();
        let edge = eval_snapshot_blocking(&edge_snap, None).unwrap();
        assert_eq!((edge.width, edge.height), (512, 512));
    }
}
