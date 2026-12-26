//! NodeCard parameter builders for detail, optical, geometry, mask, and scopes photo nodes:
//! `Presence`, `Vignette`, `FilmGrain`, `Glow`, `Sharpen`, `Denoise`, `Lut3d`,
//! `CropStraighten`, `LensCorrection`, `Offset`, `PhotoMask`, and `Scopes`.

use std::sync::{Arc, Mutex, OnceLock};

use duckx_core::{
    CropAspect, LutInterpolation, NodeParams, OffsetWrapMode, PhotoMaskMode, ScopeMode, SocketKey,
};
use duckx_render::NodeScopeTelemetry;
use gpui::{
    Bounds, IntoElement, ParentElement, PathBuilder, RenderImage, SharedString, Styled, canvas,
    div, img, point, px, size,
};
use gpui_duckx::{
    Badge, Color, FrameTier, NodeCard, NodeField, NodeFileFilter, SegmentedOption,
    Text as UiText, to_hsla,
};
use image::{Frame as ImageFrame, ImageBuffer, Rgba as ImgRgba};
use smallvec::SmallVec;

use super::{Editor, NodeCardParamCtx, effective_scalar_input, enum_dropdown_options};

const SCOPE_BG_RGB: [u8; 3] = [13, 16, 22];

struct CachedScopeImage {
    ptr: usize,
    len: usize,
    w: u32,
    h: u32,
    mode: ScopeMode,
    image: Arc<RenderImage>,
}

fn scope_image_cache() -> &'static Mutex<Vec<CachedScopeImage>> {
    static CACHE: OnceLock<Mutex<Vec<CachedScopeImage>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

#[inline]
fn blend_pixel_rgb(buf: &mut [u8], w: usize, h: usize, x: i32, y: i32, col: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || alpha <= 0.0 {
        return;
    }
    let o = (y as usize * w + x as usize) * 4;
    let a = alpha.clamp(0.0, 1.0);
    // Buffer is BGRA.
    buf[o] = (buf[o] as f32 * (1.0 - a) + col[2] as f32 * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    buf[o + 1] = (buf[o + 1] as f32 * (1.0 - a) + col[1] as f32 * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    buf[o + 2] = (buf[o + 2] as f32 * (1.0 - a) + col[0] as f32 * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    buf[o + 3] = 255;
}

fn draw_circle_aa(
    buf: &mut [u8],
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    radius: f32,
    col: [u8; 3],
    base_alpha: f32,
) {
    let x0 = (cx - radius - 2.0).floor().max(0.0) as i32;
    let x1 = (cx + radius + 2.0).ceil().min(w.saturating_sub(1) as f32) as i32;
    let y0 = (cy - radius - 2.0).floor().max(0.0) as i32;
    let y1 = (cy + radius + 2.0).ceil().min(h.saturating_sub(1) as f32) as i32;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = ((dx * dx + dy * dy).sqrt() - radius).abs();
            if dist < 1.15 {
                let cov = (1.0 - dist / 1.15).clamp(0.0, 1.0);
                blend_pixel_rgb(buf, w, h, x, y, col, base_alpha * cov);
            }
        }
    }
}

fn draw_line_aa(
    buf: &mut [u8],
    w: usize,
    h: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    col: [u8; 3],
    base_alpha: f32,
) {
    let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0) as usize;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = (x0 + (x1 - x0) * t).round() as i32;
        let y = (y0 + (y1 - y0) * t).round() as i32;
        blend_pixel_rgb(buf, w, h, x, y, col, base_alpha);
    }
}

fn cached_scope_image(tel: &NodeScopeTelemetry) -> Option<Arc<RenderImage>> {
    let rgb = tel.scope_rgb.as_ref()?;
    let w = tel.scope_w.max(1);
    let h = tel.scope_h.max(1);
    let ptr = Arc::as_ptr(rgb) as *const u8 as usize;
    let len = rgb.len();
    let mode = tel.scope_mode;

    let mut cache = scope_image_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(pos) = cache.iter().position(|e| {
        e.ptr == ptr && e.len == len && e.w == w && e.h == h && e.mode == mode
    }) {
        let img = Arc::clone(&cache[pos].image);
        let entry = cache.remove(pos);
        cache.push(entry);
        return Some(img);
    }

    let wu = w as usize;
    let hu = h as usize;
    let mut bgra = vec![0u8; wu * hu * 4];
    for p in bgra.chunks_exact_mut(4) {
        p[0] = SCOPE_BG_RGB[2];
        p[1] = SCOPE_BG_RGB[1];
        p[2] = SCOPE_BG_RGB[0];
        p[3] = 255;
    }

    let grid_col = [160u8, 175u8, 200u8];
    match mode {
        ScopeMode::Waveform | ScopeMode::Parade => {
            for frac in [0.25_f32, 0.50, 0.75] {
                let y = ((1.0 - frac) * (hu - 1) as f32).round() as i32;
                let a = if (frac - 0.50).abs() < 0.01 {
                    0.20
                } else {
                    0.12
                };
                for x in 0..wu as i32 {
                    blend_pixel_rgb(&mut bgra, wu, hu, x, y, grid_col, a);
                }
            }
            if mode == ScopeMode::Parade {
                for div_idx in [1usize, 2usize] {
                    let x = ((wu * div_idx) / 3) as i32;
                    for y in 0..hu as i32 {
                        blend_pixel_rgb(&mut bgra, wu, hu, x, y, grid_col, 0.18);
                    }
                }
            }
        }
        ScopeMode::Vectorscope => {
            let cx = (wu as f32 - 1.0) * 0.5;
            let cy = (hu as f32 - 1.0) * 0.5;
            let r_outer = wu.min(hu) as f32 * 0.44;
            let r_inner = wu.min(hu) as f32 * 0.22;
            draw_circle_aa(&mut bgra, wu, hu, cx, cy, r_outer, grid_col, 0.24);
            draw_circle_aa(&mut bgra, wu, hu, cx, cy, r_inner, grid_col, 0.14);
            draw_line_aa(&mut bgra, wu, hu, cx - r_outer, cy, cx + r_outer, cy, grid_col, 0.14);
            draw_line_aa(&mut bgra, wu, hu, cx, cy - r_outer, cx, cy + r_outer, grid_col, 0.14);
            // Subtle skin-tone I-line direction (Rec.709 Cb=-0.258, Cr=0.397 normalized).
            let norm = (0.258_f32 * 0.258 + 0.397 * 0.397).sqrt();
            let ix = cx + (-0.258 / norm) * r_outer;
            let iy = cy - (0.397 / norm) * r_outer;
            draw_line_aa(&mut bgra, wu, hu, cx, cy, ix, iy, [226, 178, 128], 0.32);

            // Subtle target dots for the 6 Rec.709 primaries/secondaries at 75% saturation.
            let targets: [([f32; 3], [u8; 3]); 6] = [
                ([0.75, 0.0, 0.0], [235, 76, 76]),
                ([0.75, 0.75, 0.0], [235, 220, 72]),
                ([0.0, 0.75, 0.0], [72, 220, 108]),
                ([0.0, 0.75, 0.75], [72, 220, 225]),
                ([0.0, 0.0, 0.75], [86, 134, 245]),
                ([0.75, 0.0, 0.75], [225, 86, 225]),
            ];
            let scale = 0.88_f32;
            let sw_m1 = (wu - 1) as f32;
            let sh_m1 = (hu - 1) as f32;
            for ([tr, tg, tb], col) in targets {
                let cb = -0.168_736 * tr - 0.331_264 * tg + 0.5 * tb;
                let cr = 0.5 * tr - 0.418_688 * tg - 0.081_312 * tb;
                let tx = (0.5 + cb * scale) * sw_m1;
                let ty = (0.5 - cr * scale) * sh_m1;
                draw_circle_aa(&mut bgra, wu, hu, tx, ty, 3.0, col, 0.55);
            }
        }
        ScopeMode::Histogram => {}
    }

    // Additive/screen composite trace onto dark monitor buffer.
    let count = (wu * hu).min(len / 3);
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
        ptr,
        len,
        w,
        h,
        mode,
        image: Arc::clone(&image),
    });
    Some(image)
}

impl Editor {
    pub(super) fn populate_node_card_photo_effects(
        &self,
        mut card: NodeCard,
        ctx: &NodeCardParamCtx<'_>,
    ) -> NodeCard {
        let obj_id = ctx.obj_id;
        let doc = ctx.doc;
        let view = ctx.view;
        let node = ctx.node;
        let ui_scale = (ctx.zoom
            * if ctx.pin_preview.is_some() {
                1.0
            } else {
                ctx.node.content_scale
            })
        .max(0.05);
        let scaled_theme = ctx.theme.scaled(ui_scale);

        match &node.params {
            NodeParams::Presence(p) => {
                let p = *p;
                let mk = |key: SocketKey, label: &'static str, val: f32, apply: fn(duckx_core::PresenceParams, f32) -> duckx_core::PresenceParams| {
                    let eff = effective_scalar_input(doc, obj_id, key, val);
                    let v = view.clone();
                    NodeField::float(key.as_str(), eff, -100.0..=100.0)
                        .label(label)
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .bipolar(true)
                        .signed(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::Presence(apply(p, next)), true, cx);
                            });
                        })
                };
                let vs = view.clone();
                card = card
                    .child(mk(SocketKey::TEXTURE, "Texture", p.texture, |mut s, x| { s.texture = x; s }))
                    .child(mk(SocketKey::CLARITY, "Clarity", p.clarity, |mut s, x| { s.clarity = x; s }))
                    .child(mk(SocketKey::DEHAZE, "Dehaze", p.dehaze, |mut s, x| { s.dehaze = x; s }))
                    .child(
                        NodeField::float(SocketKey::STRENGTH.as_str(), p.strength, 0.0..=100.0)
                            .label("Strength")
                            .unit("%")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.strength = next;
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::Presence(s), true, cx);
                                });
                            }),
                    );
            }
            NodeParams::Vignette(p) => {
                let p = *p;
                let mk = |key: SocketKey, label: &'static str, val: f32, range, step, prec, bipolar: bool, apply: fn(duckx_core::VignetteParams, f32) -> duckx_core::VignetteParams| {
                    let eff = effective_scalar_input(doc, obj_id, key, val);
                    let v = view.clone();
                    NodeField::float(key.as_str(), eff, range)
                        .label(label)
                        .step(step)
                        .precision(prec)
                        .slider(true)
                        .bipolar(bipolar)
                        .signed(bipolar)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::Vignette(apply(p, next)), true, cx);
                            });
                        })
                };
                card = card
                    .child(mk(SocketKey::AMOUNT, "Amount", p.amount, -100.0..=100.0, 1.0, 0, true, |mut s, x| { s.amount = x; s }))
                    .child(mk(SocketKey::MIDPOINT, "Midpoint", p.midpoint, 0.0..=100.0, 1.0, 0, false, |mut s, x| { s.midpoint = x; s }))
                    .child(mk(SocketKey::ROUNDNESS, "Roundness", p.roundness, -100.0..=100.0, 1.0, 0, true, |mut s, x| { s.roundness = x; s }))
                    .child(mk(SocketKey::FEATHER, "Feather", p.feather, 0.0..=100.0, 1.0, 0, false, |mut s, x| { s.feather = x; s }))
                    .child(mk(SocketKey::HIGHLIGHTS, "Highlights", p.highlights, 0.0..=100.0, 1.0, 0, false, |mut s, x| { s.highlights = x; s }))
                    .child(mk(SocketKey::STRENGTH, "Strength", p.strength, 0.0..=100.0, 1.0, 0, false, |mut s, x| { s.strength = x; s }));
            }
            NodeParams::FilmGrain(p) => {
                let p = *p;
                let mk = |key: SocketKey, label: &'static str, val: f32, range, apply: fn(duckx_core::FilmGrainParams, f32) -> duckx_core::FilmGrainParams| {
                    let eff = effective_scalar_input(doc, obj_id, key, val);
                    let v = view.clone();
                    NodeField::float(key.as_str(), eff, range)
                        .label(label)
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::FilmGrain(apply(p, next)), true, cx);
                            });
                        })
                };
                let vc = view.clone();
                let vs = view.clone();
                card = card
                    .child(mk(SocketKey::AMOUNT, "Amount", p.amount, 0.0..=100.0, |mut s, x| { s.amount = x; s }))
                    .child(mk(SocketKey::SIZE, "Size", p.size, 1.0..=100.0, |mut s, x| { s.size = x; s }))
                    .child(mk(SocketKey::ROUGHNESS, "Roughness", p.roughness, 0.0..=100.0, |mut s, x| { s.roughness = x; s }))
                    .child(
                        NodeField::bool("chromatic", p.chromatic)
                            .label("Color Grain")
                            .socket_key(None)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.chromatic = next;
                                vc.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::FilmGrain(s), false, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::int(SocketKey::SEED.as_str(), p.seed, -9999..=9999)
                            .label("Seed")
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.seed = next;
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::FilmGrain(s), false, cx);
                                });
                            }),
                    )
                    .child(mk(SocketKey::STRENGTH, "Strength", p.strength, 0.0..=100.0, |mut s, x| { s.strength = x; s }));
            }
            NodeParams::Glow(p) => {
                let p = *p;
                let mk = |key: SocketKey, label: &'static str, val: f32, range, grad: Option<Vec<Color>>, apply: fn(duckx_core::GlowParams, f32) -> duckx_core::GlowParams| {
                    let eff = effective_scalar_input(doc, obj_id, key, val);
                    let v = view.clone();
                    let mut f = NodeField::float(key.as_str(), eff, range)
                        .label(label)
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::Glow(apply(p, next)), true, cx);
                            });
                        });
                    if let Some(g) = grad {
                        f = f.track_gradient(g);
                    }
                    f
                };
                let hal_grad = vec![Color::rgb8(110, 110, 110), Color::rgb8(238, 108, 42)];
                card = card
                    .child(mk(SocketKey::AMOUNT, "Amount", p.amount, 0.0..=100.0, None, |mut s, x| { s.amount = x; s }))
                    .child(mk(SocketKey::THRESHOLD, "Threshold", p.threshold, 0.0..=100.0, None, |mut s, x| { s.threshold = x; s }))
                    .child(mk(SocketKey::RADIUS, "Radius", p.radius, 1.0..=100.0, None, |mut s, x| { s.radius = x; s }))
                    .child(mk(SocketKey::SPREAD, "Spread", p.spread, 0.0..=100.0, None, |mut s, x| { s.spread = x; s }))
                    .child(mk(SocketKey::HALATION, "Halation", p.halation, 0.0..=100.0, Some(hal_grad), |mut s, x| { s.halation = x; s }))
                    .child(mk(SocketKey::STRENGTH, "Strength", p.strength, 0.0..=100.0, None, |mut s, x| { s.strength = x; s }));
            }
            NodeParams::Sharpen(p) => {
                let p = *p;
                let mk = |key: SocketKey, label: &'static str, val: f32, range, step, prec, apply: fn(duckx_core::SharpenParams, f32) -> duckx_core::SharpenParams| {
                    let eff = effective_scalar_input(doc, obj_id, key, val);
                    let v = view.clone();
                    NodeField::float(key.as_str(), eff, range)
                        .label(label)
                        .step(step)
                        .precision(prec)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::Sharpen(apply(p, next)), true, cx);
                            });
                        })
                };
                card = card
                    .child(mk(SocketKey::AMOUNT, "Amount", p.amount, 0.0..=150.0, 1.0, 0, |mut s, x| { s.amount = x; s }))
                    .child(mk(SocketKey::RADIUS, "Radius", p.radius, 0.5..=5.0, 0.1, 1, |mut s, x| { s.radius = x; s }))
                    .child(mk(SocketKey::DETAIL, "Detail", p.detail, 0.0..=100.0, 1.0, 0, |mut s, x| { s.detail = x; s }))
                    .child(mk(SocketKey::MASKING, "Masking", p.masking, 0.0..=100.0, 1.0, 0, |mut s, x| { s.masking = x; s }))
                    .child(mk(SocketKey::STRENGTH, "Strength", p.strength, 0.0..=100.0, 1.0, 0, |mut s, x| { s.strength = x; s }));
            }
            NodeParams::Denoise(p) => {
                let p = *p;
                let mk = |key: SocketKey, label: &'static str, val: f32, apply: fn(duckx_core::DenoiseParams, f32) -> duckx_core::DenoiseParams| {
                    let eff = effective_scalar_input(doc, obj_id, key, val);
                    let v = view.clone();
                    NodeField::float(key.as_str(), eff, 0.0..=100.0)
                        .label(label)
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::Denoise(apply(p, next)), true, cx);
                            });
                        })
                };
                card = card
                    .child(mk(SocketKey::LUMINANCE_NR, "Luminance", p.luminance, |mut s, x| { s.luminance = x; s }))
                    .child(mk(SocketKey::COLOR_NR, "Color", p.color, |mut s, x| { s.color = x; s }))
                    .child(mk(SocketKey::DETAIL, "Detail", p.detail, |mut s, x| { s.detail = x; s }))
                    .child(mk(SocketKey::STRENGTH, "Strength", p.strength, |mut s, x| { s.strength = x; s }));
            }
            NodeParams::Lut3d(p) => {
                let p = p.clone();
                let vp = view.clone();
                let v_browse = view.clone();
                let v_reload = view.clone();
                let p_path = p.clone();
                let vi = view.clone();
                let p_int = p.clone();
                let vm = view.clone();
                let p_mode = p.clone();
                let vs = view.clone();
                let p_str = p.clone();
                card = card
                    .child(
                        NodeField::file_path("path", p.path.clone())
                            .label("LUT (.cube)")
                            .socket_key(None)
                            .filters(vec![NodeFileFilter::new("3D LUT", ["cube"])])
                            .on_change(move |next, _, cx| {
                                let mut s = p_path.clone();
                                s.path = next;
                                vp.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::Lut3d(s), false, cx);
                                });
                            })
                            .on_browse(move |window, cx| {
                                v_browse.update(cx, |this, cx| {
                                    this.prompt_lut_3d_file(obj_id, window, cx);
                                });
                            })
                            .on_reload(move |_, cx| {
                                v_reload.update(cx, |this, cx| {
                                    this.nodes.engine.invalidate_cache();
                                    this.nodes.last_sync_epoch = None;
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::INTENSITY.as_str(), p.intensity, 0.0..=100.0)
                            .label("Intensity")
                            .unit("%")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p_int.clone();
                                s.intensity = next;
                                vi.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::Lut3d(s), true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::dropdown_options(
                            "interpolation",
                            enum_dropdown_options(&LutInterpolation::ALL, |m| m.as_str(), |m| m.label()),
                            Some(SharedString::from(p.interpolation.as_str())),
                        )
                        .label("Method")
                        .socket_key(None)
                        .on_select(move |val, _, cx| {
                            if let Some(m) = LutInterpolation::parse(val.as_ref()) {
                                let mut s = p_mode.clone();
                                s.interpolation = m;
                                vm.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::Lut3d(s), false, cx);
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::STRENGTH.as_str(), p.strength, 0.0..=100.0)
                            .label("Strength")
                            .unit("%")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p_str.clone();
                                s.strength = next;
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::Lut3d(s), true, cx);
                                });
                            }),
                    );
            }
            NodeParams::CropStraighten(p) => {
                let p = *p;
                let va = view.clone();
                let vs = view.clone();
                let vh = view.clone();
                let vv = view.clone();
                let eff_s = effective_scalar_input(doc, obj_id, SocketKey::STRAIGHTEN, p.straighten);
                card = card
                    .child(
                        NodeField::dropdown_options(
                            "aspect",
                            enum_dropdown_options(&CropAspect::ALL, |m| m.as_str(), |m| m.label()),
                            Some(SharedString::from(p.aspect.as_str())),
                        )
                        .label("Aspect")
                        .socket_key(None)
                        .on_select(move |val, _, cx| {
                            if let Some(a) = CropAspect::parse(val.as_ref()) {
                                let mut s = p;
                                s.aspect = a;
                                va.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::CropStraighten(s), false, cx);
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::STRAIGHTEN.as_str(), eff_s, -45.0..=45.0)
                            .label("Straighten")
                            .unit("°")
                            .step(0.1)
                            .precision(1)
                            .slider(true)
                            .bipolar(true)
                            .signed(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.straighten = next;
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::CropStraighten(s), true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::bool("flip_h", p.flip_h)
                            .label("Flip Horizontal")
                            .socket_key(None)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.flip_h = next;
                                vh.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::CropStraighten(s), false, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::bool("flip_v", p.flip_v)
                            .label("Flip Vertical")
                            .socket_key(None)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.flip_v = next;
                                vv.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::CropStraighten(s), false, cx);
                                });
                            }),
                    );
            }
            NodeParams::LensCorrection(p) => {
                let p = *p;
                let mk = |key: SocketKey, label: &'static str, val: f32, range, bipolar: bool, apply: fn(duckx_core::LensCorrectionParams, f32) -> duckx_core::LensCorrectionParams| {
                    let eff = effective_scalar_input(doc, obj_id, key, val);
                    let v = view.clone();
                    NodeField::float(key.as_str(), eff, range)
                        .label(label)
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .bipolar(bipolar)
                        .signed(bipolar)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::LensCorrection(apply(p, next)), true, cx);
                            });
                        })
                };
                let vd = view.clone();
                let va = view.clone();
                card = card
                    .child(mk(SocketKey::DISTORTION, "Distortion", p.distortion, -100.0..=100.0, true, |mut s, x| { s.distortion = x; s }))
                    .child(mk(SocketKey::CHROMATIC_ABERRATION, "Chromatic", p.chromatic_aberration, -100.0..=100.0, true, |mut s, x| { s.chromatic_aberration = x; s }))
                    .child(
                        NodeField::float("defringe_purple", p.defringe_purple, 0.0..=100.0)
                            .label("Defringe")
                            .socket_key(None)
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.defringe_purple = next;
                                vd.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::LensCorrection(s), true, cx);
                                });
                            }),
                    )
                    .child(mk(SocketKey::VERTICAL, "Vertical", p.vertical, -100.0..=100.0, true, |mut s, x| { s.vertical = x; s }))
                    .child(mk(SocketKey::HORIZONTAL, "Horizontal", p.horizontal, -100.0..=100.0, true, |mut s, x| { s.horizontal = x; s }))
                    .child(
                        NodeField::bool("auto_crop", p.auto_crop)
                            .label("Auto Crop")
                            .socket_key(None)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.auto_crop = next;
                                va.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::LensCorrection(s), false, cx);
                                });
                            }),
                    );
            }
            NodeParams::Offset(p) => {
                let p = *p;
                let vx = view.clone();
                let vy = view.clone();
                let vw = view.clone();
                let eff_x = effective_scalar_input(doc, obj_id, SocketKey::OFFSET_X, p.offset_x);
                let eff_y = effective_scalar_input(doc, obj_id, SocketKey::OFFSET_Y, p.offset_y);
                card = card
                    .child(
                        NodeField::float(SocketKey::OFFSET_X.as_str(), eff_x, -4096.0..=4096.0)
                            .label("Horizontal")
                            .unit("px")
                            .step(1.0)
                            .precision(0)
                            .signed(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.offset_x = next;
                                vx.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::Offset(s), true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::OFFSET_Y.as_str(), eff_y, -4096.0..=4096.0)
                            .label("Vertical")
                            .unit("px")
                            .step(1.0)
                            .precision(0)
                            .signed(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.offset_y = next;
                                vy.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::Offset(s), true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::dropdown_options(
                            "wrap_mode",
                            enum_dropdown_options(&OffsetWrapMode::ALL, |m| m.as_str(), |m| m.label()),
                            Some(SharedString::from(p.wrap_mode.as_str())),
                        )
                        .label("Undefined")
                        .socket_key(None)
                        .on_select(move |val, _, cx| {
                            if let Some(m) = OffsetWrapMode::parse(val.as_ref()) {
                                let mut s = p;
                                s.wrap_mode = m;
                                vw.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::Offset(s), false, cx);
                                });
                            }
                        }),
                    );
            }
            NodeParams::PhotoMask(p) => {
                let p = *p;
                let vm = view.clone();
                let vf = view.clone();
                let vi = view.clone();
                card = card.child(
                    NodeField::dropdown_options(
                        "mode",
                        enum_dropdown_options(&PhotoMaskMode::ALL, |m| m.as_str(), |m| m.label()),
                        Some(SharedString::from(p.mode.as_str())),
                    )
                    .label("Mode")
                    .socket_key(None)
                    .on_select(move |val, _, cx| {
                        if let Some(m) = PhotoMaskMode::parse(val.as_ref()) {
                            let mut s = p;
                            s.mode = m;
                            vm.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::PhotoMask(s), false, cx);
                            });
                        }
                    }),
                );
                match p.mode {
                    PhotoMaskMode::LinearGradient | PhotoMaskMode::RadialGradient => {
                        card = card.child(
                            NodeField::float(SocketKey::FEATHER.as_str(), p.feather, 0.0..=100.0)
                                .label("Feather")
                                .step(1.0)
                                .precision(0)
                                .slider(true)
                                .on_change(move |next, _, cx| {
                                    let mut s = p;
                                    s.feather = next;
                                    vf.update(cx, |this, cx| {
                                        this.set_node_params(obj_id, NodeParams::PhotoMask(s), true, cx);
                                    });
                                }),
                        );
                    }
                    PhotoMaskMode::LuminosityRange => {
                        let vr = view.clone();
                        card = card
                            .child(
                                NodeField::range("luma_range", (p.range_min, p.range_max), 0.0..=1.0)
                                    .label("Range")
                                    .socket_key(None)
                                    .on_change(move |(lo, hi), _, cx| {
                                        let mut s = p;
                                        s.range_min = lo;
                                        s.range_max = hi;
                                        vr.update(cx, |this, cx| {
                                            this.set_node_params(obj_id, NodeParams::PhotoMask(s), true, cx);
                                        });
                                    }),
                            )
                            .child(
                                NodeField::float("falloff", p.falloff, 0.0..=100.0)
                                    .label("Falloff")
                                    .socket_key(None)
                                    .step(1.0)
                                    .precision(0)
                                    .slider(true)
                                    .on_change(move |next, _, cx| {
                                        let mut s = p;
                                        s.falloff = next;
                                        vf.update(cx, |this, cx| {
                                            this.set_node_params(obj_id, NodeParams::PhotoMask(s), true, cx);
                                        });
                                    }),
                            );
                    }
                    PhotoMaskMode::ColorRange => {
                        let vt = view.clone();
                        let vs = view.clone();
                        card = card
                            .child(
                                NodeField::float(SocketKey::TOLERANCE.as_str(), p.tolerance, 0.0..=100.0)
                                    .label("Tolerance")
                                    .step(1.0)
                                    .precision(0)
                                    .slider(true)
                                    .on_change(move |next, _, cx| {
                                        let mut s = p;
                                        s.tolerance = next;
                                        vt.update(cx, |this, cx| {
                                            this.set_node_params(obj_id, NodeParams::PhotoMask(s), true, cx);
                                        });
                                    }),
                            )
                            .child(
                                NodeField::float(SocketKey::SOFTNESS.as_str(), p.softness, 0.0..=100.0)
                                    .label("Softness")
                                    .step(1.0)
                                    .precision(0)
                                    .slider(true)
                                    .on_change(move |next, _, cx| {
                                        let mut s = p;
                                        s.softness = next;
                                        vs.update(cx, |this, cx| {
                                            this.set_node_params(obj_id, NodeParams::PhotoMask(s), true, cx);
                                        });
                                    }),
                            );
                    }
                }
                card = card.child(
                    NodeField::bool("invert", p.invert)
                        .label("Invert")
                        .socket_key(None)
                        .on_change(move |next, _, cx| {
                            let mut s = p;
                            s.invert = next;
                            vi.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::PhotoMask(s), false, cx);
                            });
                        }),
                );
            }
            NodeParams::Scopes(p) => {
                let p = *p;
                let opts = ScopeMode::ALL
                    .iter()
                    .map(|m| match m {
                        ScopeMode::Histogram => {
                            SegmentedOption::new("Hist").tooltip("Histogram")
                        }
                        ScopeMode::Waveform => {
                            SegmentedOption::new("Wave").tooltip("Waveform")
                        }
                        ScopeMode::Parade => {
                            SegmentedOption::new("Parade").tooltip("RGB Parade")
                        }
                        ScopeMode::Vectorscope => {
                            SegmentedOption::new("Vector").tooltip("Vectorscope")
                        }
                    })
                    .collect();
                let sel_idx = ScopeMode::ALL.iter().position(|m| *m == p.mode).unwrap_or(0);
                let vm = view.clone();
                card = card.child(
                    NodeField::segmented("mode", opts, sel_idx)
                        .socket_key(None)
                        .show_label(false)
                        .on_select(move |idx, _, cx| {
                            if let Some(&next_mode) = ScopeMode::ALL.get(idx) {
                                vm.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Scopes(duckx_core::ScopesParams {
                                            mode: next_mode,
                                        }),
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                );

                let tel = self.nodes.scope_telemetry.get(&obj_id).cloned();
                let radius = scaled_theme.frame.radius(FrameTier::Small);
                let med_pad = scaled_theme.frame.padding(FrameTier::Medium);
                let inner_w = (ctx.card_width * ctx.zoom - 4.0 * med_pad - 2.0).max(24.0);
                let scope_bg = Color::rgb8(SCOPE_BG_RGB[0], SCOPE_BG_RGB[1], SCOPE_BG_RGB[2]);
                let scope_border = scaled_theme.field.border;
                let scope_box = if let Some(t) = tel {
                    let viewport = if p.mode == ScopeMode::Vectorscope {
                        let vec_d = (156.0 * ui_scale)
                            .min((inner_w - 8.0 * ctx.zoom).max(24.0))
                            .max(24.0);
                        let content: gpui::AnyElement = if let Some(scope_img) =
                            cached_scope_image(&t)
                        {
                            img(scope_img)
                                .w(px(vec_d))
                                .h(px(vec_d))
                                .into_any_element()
                        } else {
                            div().w(px(vec_d)).h(px(vec_d)).into_any_element()
                        };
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
                            .child(content)
                    } else if let Some(scope_img) = cached_scope_image(&t) {
                        div()
                            .w_full()
                            .h(px(124.0 * ui_scale))
                            .rounded(px(radius))
                            .bg(to_hsla(scope_bg))
                            .border_1()
                            .border_color(to_hsla(scope_border))
                            .overflow_hidden()
                            .child(img(scope_img).size_full())
                    } else {
                        let t_draw = t.clone();
                        let paint = canvas(
                            move |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                let x0 = bounds.origin.x.as_f32();
                                let y0 = bounds.origin.y.as_f32();
                                let w = bounds.size.width.as_f32().max(1.0);
                                let h = bounds.size.height.as_f32().max(1.0);

                                // Subtle 25/50/75% vertical grid lines.
                                for frac in [0.25_f32, 0.50, 0.75] {
                                    let gx = x0 + frac * w;
                                    let alpha = if (frac - 0.50).abs() < 0.01 {
                                        0.16
                                    } else {
                                        0.10
                                    };
                                    window.paint_quad(gpui::quad(
                                        Bounds {
                                            origin: point(px(gx), px(y0)),
                                            size: size(px(1.0), px(h)),
                                        },
                                        px(0.0),
                                        to_hsla(Color::rgba8(180, 195, 220, alpha)),
                                        px(0.0),
                                        to_hsla(Color::TRANSPARENT),
                                        gpui::BorderStyle::Solid,
                                    ));
                                }

                                let channels = [
                                    (&t_draw.hist_r, Color::rgba8(240, 82, 82, 0.48)),
                                    (&t_draw.hist_g, Color::rgba8(82, 214, 118, 0.48)),
                                    (&t_draw.hist_b, Color::rgba8(90, 152, 250, 0.48)),
                                    (&t_draw.hist_luma, Color::rgba8(235, 240, 248, 0.22)),
                                ];
                                for (bins, col) in channels {
                                    let max_v = bins.iter().copied().max().unwrap_or(1).max(1) as f32;
                                    let mut pb = PathBuilder::fill();
                                    pb.move_to(point(px(x0), px(y0 + h)));
                                    for (i, &val) in bins.iter().enumerate() {
                                        let fx = i as f32 / 255.0;
                                        let fy = (val as f32 / max_v).sqrt();
                                        pb.line_to(point(px(x0 + fx * w), px(y0 + (1.0 - fy) * h)));
                                    }
                                    pb.line_to(point(px(x0 + w), px(y0 + h)));
                                    pb.close();
                                    if let Ok(path) = pb.build() {
                                        window.paint_path(path, to_hsla(col));
                                    }
                                }
                            },
                        )
                        .size_full();
                        div()
                            .w_full()
                            .h(px(120.0 * ui_scale))
                            .rounded(px(radius))
                            .bg(to_hsla(scope_bg))
                            .border_1()
                            .border_color(to_hsla(scope_border))
                            .overflow_hidden()
                            .child(paint)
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
                                        .density(ctx.density),
                                )
                                .child(
                                    Badge::new(format!("H {:.1}%", t.clip_highlight_pct))
                                        .mono()
                                        .theme(scaled_theme.clone())
                                        .density(ctx.density),
                                ),
                        )
                        .into_any_element()
                } else {
                    div()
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
                        .into_any_element()
                };
                card = card.child(NodeField::custom("scope_view", scope_box));
            }
            _ => {}
        }
        card
    }
}
