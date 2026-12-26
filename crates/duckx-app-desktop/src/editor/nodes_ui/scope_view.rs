//! High-resolution Scopes node viewport renderer:
//! opaque phosphor trace `RenderImage` cache overlaid with crisp GPUI vector
//! graticules, target reticles, and monospace labels, plus a true 7-layer
//! additive vector RGB Histogram.

use std::sync::{Arc, Mutex, OnceLock};

use duckx_core::ScopeMode;
use duckx_render::NodeScopeTelemetry;
use gpui::{
    AnyElement, App, Font, FontFeatures, FontStyle, FontWeight, IntoElement, ParentElement,
    PathBuilder, RenderImage, SharedString, Styled, TextAlign, TextRun, Window, canvas, div, img,
    point, px,
};
use gpui_duckx::{
    Badge, Color, Density, FrameTier, MONO_FONT_FAMILY, Text as UiText, Theme, to_hsla,
};
use image::{Frame as ImageFrame, ImageBuffer, Rgba as ImgRgba};
use smallvec::SmallVec;

const SCOPE_BG_RGB: [u8; 3] = [11, 14, 20];

struct CachedScopeImage {
    generation: u64,
    mode: ScopeMode,
    image: Arc<RenderImage>,
}

type ScopeImageCache = Mutex<Vec<CachedScopeImage>>;

fn scope_image_cache() -> &'static ScopeImageCache {
    static CACHE: OnceLock<ScopeImageCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn cached_scope_trace_image(tel: &NodeScopeTelemetry) -> Option<Arc<RenderImage>> {
    let rgb = tel.scope_rgb.as_ref()?;
    let w = tel.scope_w.max(1);
    let h = tel.scope_h.max(1);
    let generation = tel.generation;
    let mode = tel.scope_mode;

    let mut cache = scope_image_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(pos) = cache
        .iter()
        .position(|e| e.generation == generation && e.mode == mode)
    {
        let image = Arc::clone(&cache[pos].image);
        let entry = cache.remove(pos);
        cache.push(entry);
        return Some(image);
    }

    let wu = w as usize;
    let hu = h as usize;
    let mut bgra = vec![0u8; wu * hu * 4];
    for p in bgra.as_chunks_mut::<4>().0 {
        p[0] = SCOPE_BG_RGB[2];
        p[1] = SCOPE_BG_RGB[1];
        p[2] = SCOPE_BG_RGB[0];
        p[3] = 255;
    }

    // Additive composite of the phosphor trace onto the opaque dark monitor base.
    // Keeping the image opaque avoids straight-alpha bilinear fringing in GPUI.
    let count = (wu * hu).min(rgb.len() / 3);
    for i in 0..count {
        let s = i * 3;
        let r = rgb[s];
        let g = rgb[s + 1];
        let b = rgb[s + 2];
        if r == 0 && g == 0 && b == 0 {
            continue;
        }
        let d = i * 4;
        bgra[d] = bgra[d].saturating_add(b);
        bgra[d + 1] = bgra[d + 1].saturating_add(g);
        bgra[d + 2] = bgra[d + 2].saturating_add(r);
        bgra[d + 3] = 255;
    }

    let buffer = ImageBuffer::<ImgRgba<u8>, _>::from_raw(w, h, bgra)?;
    let image = Arc::new(RenderImage::new(SmallVec::<[ImageFrame; 1]>::from_elem(
        ImageFrame::new(buffer),
        1,
    )));
    if cache.len() >= 16 {
        cache.remove(0);
    }
    cache.push(CachedScopeImage {
        generation,
        mode,
        image: Arc::clone(&image),
    });
    Some(image)
}

struct NormalizedHistogram {
    rn: [f32; 256],
    gn: [f32; 256],
    bn: [f32; 256],
    ln: [f32; 256],
    rg: [f32; 256],
    gb: [f32; 256],
    rb: [f32; 256],
    rgb: [f32; 256],
}

type HistogramCache = Mutex<Vec<(u64, Arc<NormalizedHistogram>)>>;

fn histogram_cache() -> &'static HistogramCache {
    static CACHE: OnceLock<HistogramCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn cached_normalized_histogram(tel: &NodeScopeTelemetry) -> Arc<NormalizedHistogram> {
    let generation = tel.generation;
    let mut cache = histogram_cache().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(pos) = cache.iter().position(|(g, _)| *g == generation) {
        let hist = Arc::clone(&cache[pos].1);
        let entry = cache.remove(pos);
        cache.push(entry);
        return hist;
    }

    let r_bins = &tel.hist_r;
    let g_bins = &tel.hist_g;
    let b_bins = &tel.hist_b;
    let l_bins = &tel.hist_luma;

    // Shared clipped-spike-tolerant normalization so channel heights stay true.
    let mut interior_max = 0u32;
    let mut overall_max = 0u32;
    for i in 0..256 {
        let m = r_bins[i].max(g_bins[i]).max(b_bins[i]);
        overall_max = overall_max.max(m);
        if (2..254).contains(&i) {
            interior_max = interior_max.max(m);
        }
    }
    let ref_max = if interior_max > 0 {
        interior_max.max(overall_max / 5)
    } else {
        overall_max.max(1)
    } as f32;

    let mut out = NormalizedHistogram {
        rn: [0.0; 256],
        gn: [0.0; 256],
        bn: [0.0; 256],
        ln: [0.0; 256],
        rg: [0.0; 256],
        gb: [0.0; 256],
        rb: [0.0; 256],
        rgb: [0.0; 256],
    };
    for i in 0..256 {
        let rv = (r_bins[i] as f32 / ref_max).clamp(0.0, 1.0).powf(0.60);
        let gv = (g_bins[i] as f32 / ref_max).clamp(0.0, 1.0).powf(0.60);
        let bv = (b_bins[i] as f32 / ref_max).clamp(0.0, 1.0).powf(0.60);
        let lv = (l_bins[i] as f32 / ref_max).clamp(0.0, 1.0).powf(0.60);
        out.rn[i] = rv;
        out.gn[i] = gv;
        out.bn[i] = bv;
        out.ln[i] = lv;
        out.rg[i] = rv.min(gv);
        out.gb[i] = gv.min(bv);
        out.rb[i] = rv.min(bv);
        out.rgb[i] = rv.min(gv).min(bv);
    }

    let hist = Arc::new(out);
    if cache.len() >= 16 {
        cache.remove(0);
    }
    cache.push((generation, Arc::clone(&hist)));
    hist
}

#[inline]
fn paint_line(
    window: &mut Window,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    stroke_w: f32,
    color: Color,
) {
    let mut pb = PathBuilder::stroke(px(stroke_w));
    pb.move_to(point(px(x0), px(y0)));
    pb.line_to(point(px(x1), px(y1)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, to_hsla(color));
    }
}

fn paint_circle(
    window: &mut Window,
    cx: f32,
    cy: f32,
    r: f32,
    stroke_w: f32,
    segments: usize,
    color: Color,
) {
    let segs = segments.max(12);
    let mut pb = PathBuilder::stroke(px(stroke_w));
    for i in 0..segs {
        let ang = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let p = point(px(cx + r * ang.cos()), px(cy + r * ang.sin()));
        if i == 0 {
            pb.move_to(p);
        } else {
            pb.line_to(p);
        }
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, to_hsla(color));
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_mono_label(
    window: &mut Window,
    cx: &mut App,
    text: &'static str,
    x: f32,
    y: f32,
    font_px: f32,
    color: Color,
    center_x: bool,
    center_y: bool,
) {
    if font_px < 5.5 {
        return;
    }
    let font = Font {
        family: SharedString::from(MONO_FONT_FAMILY),
        weight: FontWeight::MEDIUM,
        style: FontStyle::Normal,
        features: FontFeatures::default(),
        fallbacks: None,
    };
    let run = TextRun {
        len: text.len(),
        font,
        color: to_hsla(color),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped =
        window
            .text_system()
            .shape_line(SharedString::from(text), px(font_px), &[run], None);
    let line_h = font_px * 1.15;
    let ox = if center_x {
        x - shaped.width.as_f32() * 0.5
    } else {
        x
    };
    let oy = if center_y { y - line_h * 0.5 } else { y };
    let _ = shaped.paint(
        point(px(ox), px(oy)),
        px(line_h),
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

fn paint_hist_fill(
    window: &mut Window,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    vals: &[f32; 256],
    color: Color,
) {
    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(x0), px(y0 + h)));
    for (i, &fy) in vals.iter().enumerate() {
        let fx = i as f32 / 255.0;
        pb.line_to(point(px(x0 + fx * w), px(y0 + (1.0 - fy) * h)));
    }
    pb.line_to(point(px(x0 + w), px(y0 + h)));
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, to_hsla(color));
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_hist_stroke(
    window: &mut Window,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    vals: &[f32; 256],
    stroke_w: f32,
    color: Color,
) {
    let mut pb = PathBuilder::stroke(px(stroke_w));
    for (i, &fy) in vals.iter().enumerate() {
        let fx = i as f32 / 255.0;
        let p = point(px(x0 + fx * w), px(y0 + (1.0 - fy) * h));
        if i == 0 {
            pb.move_to(p);
        } else {
            pb.line_to(p);
        }
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, to_hsla(color));
    }
}

fn build_vectorscope_viewport(
    tel: &NodeScopeTelemetry,
    inner_w: f32,
    ui_scale: f32,
    zoom: f32,
    radius: f32,
    scope_bg: Color,
    scope_border: Color,
) -> AnyElement {
    let max_d = (inner_w - 8.0 * zoom).max(24.0);
    let vec_d = max_d.min(260.0 * ui_scale).max((164.0 * ui_scale).min(max_d));
    let trace_el: AnyElement = if let Some(scope_img) = cached_scope_trace_image(tel) {
        img(scope_img).size_full().into_any_element()
    } else {
        div().size_full().into_any_element()
    };

    let graticule = canvas(
        move |bounds, _, _| bounds,
        move |bounds, _, window, cx| {
            let x0 = bounds.origin.x.as_f32();
            let y0 = bounds.origin.y.as_f32();
            let w = bounds.size.width.as_f32().max(1.0);
            let h = bounds.size.height.as_f32().max(1.0);
            let d = w.min(h);
            let center_x = x0 + w * 0.5;
            let center_y = y0 + h * 0.5;
            let r_outer = d * 0.44;
            let stroke_thin = (0.9 * ui_scale).clamp(0.65, 1.8);
            let stroke_med = (1.1 * ui_scale).clamp(0.75, 2.2);
            let stroke_ret = (1.15 * ui_scale).clamp(0.8, 2.2);

            // Concentric reference rings.
            paint_circle(
                window,
                center_x,
                center_y,
                r_outer,
                stroke_med,
                96,
                Color::rgba8(176, 192, 218, 0.26),
            );
            paint_circle(
                window,
                center_x,
                center_y,
                d * 0.33,
                stroke_thin,
                96,
                Color::rgba8(176, 192, 218, 0.10),
            );
            paint_circle(
                window,
                center_x,
                center_y,
                d * 0.22,
                stroke_thin,
                96,
                Color::rgba8(176, 192, 218, 0.14),
            );
            paint_circle(
                window,
                center_x,
                center_y,
                (d * 0.022).max(1.5),
                stroke_thin,
                32,
                Color::rgba8(190, 204, 228, 0.22),
            );

            // Radial degree ticks every 15 degrees around the outer ring.
            for step in 0..24 {
                let deg = step as f32 * 15.0;
                let rad = deg.to_radians();
                let tick_len = if step % 2 == 0 { d * 0.032 } else { d * 0.018 };
                let r0 = r_outer - tick_len;
                let cos = rad.cos();
                let sin = rad.sin();
                paint_line(
                    window,
                    center_x + cos * r0,
                    center_y + sin * r0,
                    center_x + cos * r_outer,
                    center_y + sin * r_outer,
                    stroke_thin,
                    Color::rgba8(176, 192, 218, 0.20),
                );
            }

            // Crosshair axes.
            let axis_col = Color::rgba8(176, 192, 218, 0.14);
            paint_line(
                window,
                center_x - r_outer,
                center_y,
                center_x + r_outer,
                center_y,
                stroke_thin,
                axis_col,
            );
            paint_line(
                window,
                center_x,
                center_y - r_outer,
                center_x,
                center_y + r_outer,
                stroke_thin,
                axis_col,
            );

            // Skin-tone I-line (Rec.709 Cb=-0.258, Cr=0.397 normalized).
            let norm = (0.258_f32 * 0.258 + 0.397 * 0.397).sqrt();
            let ix = center_x + (-0.258 / norm) * r_outer;
            let iy = center_y - (0.397 / norm) * r_outer;
            paint_line(
                window,
                center_x,
                center_y,
                ix,
                iy,
                stroke_med,
                Color::rgba8(235, 184, 130, 0.48),
            );

            // Rec.709 75%-saturation primary/secondary target reticles and labels.
            let targets: [(&'static str, [f32; 3], [u8; 3]); 6] = [
                ("R", [0.75, 0.0, 0.0], [235, 86, 86]),
                ("Yl", [0.75, 0.75, 0.0], [235, 218, 82]),
                ("G", [0.0, 0.75, 0.0], [82, 222, 114]),
                ("Cy", [0.0, 0.75, 0.75], [82, 222, 228]),
                ("B", [0.0, 0.0, 0.75], [96, 144, 248]),
                ("Mg", [0.75, 0.0, 0.75], [228, 96, 228]),
            ];
            let half = 4.5 * ui_scale;
            let arm = 2.5 * ui_scale;
            let cross = 1.5 * ui_scale;
            let font_px = (8.0 * ui_scale).clamp(5.5, 14.0);
            let margin = 6.0 * ui_scale;
            for (label, [tr, tg, tb], [cr_u, cg_u, cb_u]) in targets {
                let cb = -0.168_736 * tr - 0.331_264 * tg + 0.5 * tb;
                let cr = 0.5 * tr - 0.418_688 * tg - 0.081_312 * tb;
                let tx = x0 + (0.5 + cb * 0.88) * d;
                let ty = y0 + (0.5 - cr * 0.88) * d;
                let ret_col = Color::rgba8(cr_u, cg_u, cb_u, 0.78);
                let cross_col = Color::rgba8(cr_u, cg_u, cb_u, 0.45);

                // Corner brackets.
                paint_line(window, tx - half, ty - half, tx - half + arm, ty - half, stroke_ret, ret_col);
                paint_line(window, tx - half, ty - half, tx - half, ty - half + arm, stroke_ret, ret_col);
                paint_line(window, tx + half, ty - half, tx + half - arm, ty - half, stroke_ret, ret_col);
                paint_line(window, tx + half, ty - half, tx + half, ty - half + arm, stroke_ret, ret_col);
                paint_line(window, tx - half, ty + half, tx - half + arm, ty + half, stroke_ret, ret_col);
                paint_line(window, tx - half, ty + half, tx - half, ty + half - arm, stroke_ret, ret_col);
                paint_line(window, tx + half, ty + half, tx + half - arm, ty + half, stroke_ret, ret_col);
                paint_line(window, tx + half, ty + half, tx + half, ty + half - arm, stroke_ret, ret_col);

                // Tiny center cross.
                paint_line(window, tx - cross, ty, tx + cross, ty, stroke_thin, cross_col);
                paint_line(window, tx, ty - cross, tx, ty + cross, stroke_thin, cross_col);

                // Radially outward label.
                let dx = tx - center_x;
                let dy = ty - center_y;
                let dist = (dx * dx + dy * dy).sqrt().max(1.0);
                let lx = (tx + (dx / dist) * (11.0 * ui_scale)).clamp(x0 + margin, x0 + w - margin);
                let ly = (ty + (dy / dist) * (11.0 * ui_scale)).clamp(y0 + margin, y0 + h - margin);
                paint_mono_label(
                    window,
                    cx,
                    label,
                    lx,
                    ly,
                    font_px,
                    Color::rgba8(cr_u, cg_u, cb_u, 0.88),
                    true,
                    true,
                );
            }
        },
    )
    .absolute()
    .inset_0();

    div()
        .w_full()
        .h(px(vec_d + 8.0 * ui_scale))
        .rounded(px(radius))
        .bg(to_hsla(scope_bg))
        .border_1()
        .border_color(to_hsla(scope_border))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .relative()
                .w(px(vec_d))
                .h(px(vec_d))
                .child(trace_el)
                .child(graticule),
        )
        .into_any_element()
}

fn build_wave_or_parade_viewport(
    mode: ScopeMode,
    tel: &NodeScopeTelemetry,
    inner_w: f32,
    ui_scale: f32,
    radius: f32,
    scope_bg: Color,
    scope_border: Color,
) -> AnyElement {
    let wave_h = (inner_w * 0.60).clamp(124.0 * ui_scale, 200.0 * ui_scale);
    let trace_el: AnyElement = if let Some(scope_img) = cached_scope_trace_image(tel) {
        img(scope_img).size_full().into_any_element()
    } else {
        div().size_full().into_any_element()
    };

    let graticule = canvas(
        move |bounds, _, _| bounds,
        move |bounds, _, window, cx| {
            let x0 = bounds.origin.x.as_f32();
            let y0 = bounds.origin.y.as_f32();
            let w = bounds.size.width.as_f32().max(1.0);
            let h = bounds.size.height.as_f32().max(1.0);
            let stroke_thin = (0.9 * ui_scale).clamp(0.65, 1.8);
            let tick_len = 4.0 * ui_scale;
            let font_px = (7.5 * ui_scale).clamp(5.5, 13.0);

            // Short edge ticks every 10%.
            let tick_col = Color::rgba8(176, 192, 218, 0.22);
            for step in 1..10 {
                let frac = step as f32 / 10.0;
                let gy = y0 + (1.0 - frac) * h;
                paint_line(window, x0, gy, x0 + tick_len, gy, stroke_thin, tick_col);
                paint_line(window, x0 + w - tick_len, gy, x0 + w, gy, stroke_thin, tick_col);
            }

            // Horizontal IRE lines at 25 / 50 / 75%.
            for (frac, alpha) in [(0.25_f32, 0.13), (0.50, 0.20), (0.75, 0.13)] {
                let gy = y0 + (1.0 - frac) * h;
                paint_line(
                    window,
                    x0,
                    gy,
                    x0 + w,
                    gy,
                    stroke_thin,
                    Color::rgba8(176, 192, 218, alpha),
                );
            }

            let label_col = Color::rgba8(186, 200, 224, 0.56);
            let lx = x0 + 4.0 * ui_scale;
            if mode == ScopeMode::Parade {
                for div_idx in [1usize, 2usize] {
                    let gx = x0 + (w * div_idx as f32) / 3.0;
                    paint_line(
                        window,
                        gx,
                        y0,
                        gx,
                        y0 + h,
                        stroke_thin,
                        Color::rgba8(176, 192, 218, 0.24),
                    );
                }
                for (label, frac) in [("75", 0.75_f32), ("50", 0.50), ("25", 0.25)] {
                    let gy = y0 + (1.0 - frac) * h;
                    paint_mono_label(window, cx, label, lx, gy, font_px, label_col, false, true);
                }
                let third_w = w / 3.0;
                for (idx, (label, col)) in [
                    ("R", Color::rgba8(242, 92, 92, 0.78)),
                    ("G", Color::rgba8(86, 224, 122, 0.78)),
                    ("B", Color::rgba8(98, 156, 250, 0.78)),
                ]
                .into_iter()
                .enumerate()
                {
                    let px_x = x0 + (idx as f32 + 1.0) * third_w - 6.0 * ui_scale;
                    paint_mono_label(
                        window,
                        cx,
                        label,
                        px_x,
                        y0 + 7.5 * ui_scale,
                        font_px,
                        col,
                        true,
                        true,
                    );
                }
            } else {
                paint_mono_label(window, cx, "100", lx, y0 + 7.5 * ui_scale, font_px, label_col, false, true);
                paint_mono_label(window, cx, "75", lx, y0 + 0.25 * h, font_px, label_col, false, true);
                paint_mono_label(window, cx, "50", lx, y0 + 0.50 * h, font_px, label_col, false, true);
                paint_mono_label(window, cx, "25", lx, y0 + 0.75 * h, font_px, label_col, false, true);
                paint_mono_label(window, cx, "0", lx, y0 + h - 7.5 * ui_scale, font_px, label_col, false, true);
            }
        },
    )
    .absolute()
    .inset_0();

    div()
        .relative()
        .w_full()
        .h(px(wave_h))
        .rounded(px(radius))
        .bg(to_hsla(scope_bg))
        .border_1()
        .border_color(to_hsla(scope_border))
        .overflow_hidden()
        .child(trace_el)
        .child(graticule)
        .into_any_element()
}

fn build_histogram_viewport(
    tel: &NodeScopeTelemetry,
    inner_w: f32,
    ui_scale: f32,
    radius: f32,
    scope_bg: Color,
    scope_border: Color,
) -> AnyElement {
    let hist_h = (inner_w * 0.56).clamp(120.0 * ui_scale, 184.0 * ui_scale);
    let hist = cached_normalized_histogram(tel);

    let paint = canvas(
        move |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let x0 = bounds.origin.x.as_f32();
            let y0 = bounds.origin.y.as_f32();
            let w = bounds.size.width.as_f32().max(1.0);
            let h = bounds.size.height.as_f32().max(1.0);
            let stroke_thin = (0.9 * ui_scale).clamp(0.65, 1.8);
            let stroke_top = (1.1 * ui_scale).clamp(0.75, 2.0);

            // Subtle vertical 25/50/75% and horizontal 33/66% grid lines.
            for (frac, alpha) in [(0.25_f32, 0.10), (0.50, 0.16), (0.75, 0.10)] {
                let gx = x0 + frac * w;
                paint_line(
                    window,
                    gx,
                    y0,
                    gx,
                    y0 + h,
                    stroke_thin,
                    Color::rgba8(180, 195, 220, alpha),
                );
            }
            for frac in [0.333_f32, 0.667] {
                let gy = y0 + frac * h;
                paint_line(
                    window,
                    x0,
                    gy,
                    x0 + w,
                    gy,
                    stroke_thin,
                    Color::rgba8(180, 195, 220, 0.09),
                );
            }

            // 7-layer exact additive RGB overlap fills.
            paint_hist_fill(window, x0, y0, w, h, &hist.rn, Color::rgba8(224, 62, 62, 0.82));
            paint_hist_fill(window, x0, y0, w, h, &hist.gn, Color::rgba8(56, 202, 96, 0.82));
            paint_hist_fill(window, x0, y0, w, h, &hist.bn, Color::rgba8(64, 130, 246, 0.82));
            paint_hist_fill(window, x0, y0, w, h, &hist.rg, Color::rgba8(232, 204, 62, 0.86));
            paint_hist_fill(window, x0, y0, w, h, &hist.gb, Color::rgba8(56, 202, 222, 0.86));
            paint_hist_fill(window, x0, y0, w, h, &hist.rb, Color::rgba8(212, 76, 222, 0.86));
            paint_hist_fill(window, x0, y0, w, h, &hist.rgb, Color::rgba8(218, 224, 234, 0.86));

            // Crisp top-edge outlines.
            paint_hist_stroke(window, x0, y0, w, h, &hist.rn, stroke_top, Color::rgba8(255, 108, 108, 0.95));
            paint_hist_stroke(window, x0, y0, w, h, &hist.gn, stroke_top, Color::rgba8(96, 236, 134, 0.95));
            paint_hist_stroke(window, x0, y0, w, h, &hist.bn, stroke_top, Color::rgba8(112, 168, 255, 0.95));
            paint_hist_stroke(window, x0, y0, w, h, &hist.ln, stroke_thin, Color::rgba8(240, 244, 252, 0.35));
        },
    )
    .size_full();

    div()
        .w_full()
        .h(px(hist_h))
        .rounded(px(radius))
        .bg(to_hsla(scope_bg))
        .border_1()
        .border_color(to_hsla(scope_border))
        .overflow_hidden()
        .child(paint)
        .into_any_element()
}

pub(super) fn build_scopes_view(
    mode: ScopeMode,
    tel: Option<Arc<NodeScopeTelemetry>>,
    inner_w: f32,
    ui_scale: f32,
    zoom: f32,
    scaled_theme: &Theme,
    density: Density,
) -> AnyElement {
    let radius = scaled_theme.frame.radius(FrameTier::Small);
    let scope_bg = Color::rgb8(SCOPE_BG_RGB[0], SCOPE_BG_RGB[1], SCOPE_BG_RGB[2]);
    let scope_border = scaled_theme.field.border;

    let Some(t) = tel else {
        return div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(80.0 * ui_scale))
            .px(px(4.0 * ui_scale))
            .rounded(px(radius))
            .bg(to_hsla(scaled_theme.field.bg))
            .border_1()
            .border_color(to_hsla(scaled_theme.field.border))
            .flex()
            .items_center()
            .justify_center()
            .child(
                UiText::new("Connect to Output Image")
                    .xs()
                    .muted()
                    .truncate()
                    .theme(scaled_theme.clone()),
            )
            .into_any_element();
    };

    let viewport = match mode {
        ScopeMode::Vectorscope => {
            build_vectorscope_viewport(&t, inner_w, ui_scale, zoom, radius, scope_bg, scope_border)
        }
        ScopeMode::Waveform | ScopeMode::Parade => build_wave_or_parade_viewport(
            mode,
            &t,
            inner_w,
            ui_scale,
            radius,
            scope_bg,
            scope_border,
        ),
        ScopeMode::Histogram => {
            build_histogram_viewport(&t, inner_w, ui_scale, radius, scope_bg, scope_border)
        }
    };

    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(4.0 * ui_scale))
        .child(viewport)
        .child(
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_row()
                .justify_between()
                .gap(px(4.0 * ui_scale))
                .child(
                    Badge::new(format!("S {:.1}%", t.clip_shadow_pct))
                        .mono()
                        .theme(scaled_theme.clone())
                        .density(density),
                )
                .child(
                    Badge::new(format!("H {:.1}%", t.clip_highlight_pct))
                        .mono()
                        .theme(scaled_theme.clone())
                        .density(density),
                ),
        )
        .into_any_element()
}
