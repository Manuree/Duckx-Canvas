//! NodeCard parameter builders for tonal photo-editing nodes:
//! `Light`, `WhiteBalance`, `ToneCurve`, `BlackAndWhite`, and `ColorCalibration`.

use duckx_core::{
    ColorBand, ColorCalibrationParams, CurveChannel, LightParams, NodeParams,
    SocketKey, ToneCurveParams, WhiteBalanceParams, default_curve_points,
};
use gpui::{ParentElement, SharedString, Styled, div, px};
use gpui_duckx::{
    Button, Color, CurveEditor, CurveHistogram, NodeCard, NodeField, SegmentedOption,
};

use super::{Editor, NodeCardParamCtx, effective_scalar_input};

fn strength_field(
    view: &gpui::Entity<Editor>,
    obj_id: duckx_core::ObjectId,
    eff_strength: f32,
    build: impl Fn(f32) -> NodeParams + 'static,
) -> gpui_duckx::NodeFloat {
    let v = view.clone();
    NodeField::float(SocketKey::STRENGTH.as_str(), eff_strength, 0.0..=100.0)
        .label("Strength")
        .unit("%")
        .step(1.0)
        .precision(0)
        .slider(true)
        .on_change(move |next, _, cx| {
            let p = build(next);
            v.update(cx, |this, cx| {
                this.set_node_params(obj_id, p, true, cx);
            });
        })
}

fn histogram_from_telemetry(
    tel: &duckx_render::NodeScopeTelemetry,
    ch: CurveChannel,
) -> CurveHistogram {
    let norm = |bins: &[u32; 256]| -> Vec<f32> {
        let max_v = bins.iter().copied().max().unwrap_or(1).max(1) as f32;
        bins.iter().map(|&v| (v as f32 / max_v).sqrt()).collect()
    };
    let active = match ch {
        CurveChannel::Master | CurveChannel::Luma => &tel.hist_luma,
        CurveChannel::Red => &tel.hist_r,
        CurveChannel::Green => &tel.hist_g,
        CurveChannel::Blue => &tel.hist_b,
    };
    CurveHistogram {
        r: norm(&tel.hist_r),
        g: norm(&tel.hist_g),
        b: norm(&tel.hist_b),
        luma: norm(active),
    }
}

impl Editor {
    pub(super) fn populate_node_card_photo_tone(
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
            NodeParams::Light(p) => {
                let p = *p;
                let mk = |key: SocketKey, label: &'static str, val: f32, range, step, prec, unit: &'static str, apply: fn(LightParams, f32) -> LightParams| {
                    let eff = effective_scalar_input(doc, obj_id, key, val);
                    let v = view.clone();
                    NodeField::float(key.as_str(), eff, range)
                        .label(label)
                        .unit(unit)
                        .step(step)
                        .precision(prec)
                        .slider(true)
                        .bipolar(true)
                        .signed(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::Light(apply(p, next)), true, cx);
                            });
                        })
                };
                card = card
                    .child(mk(SocketKey::EXPOSURE, "Exposure", p.exposure, -5.0..=5.0, 0.05, 2, "EV", |mut s, x| { s.exposure = x; s }))
                    .child(mk(SocketKey::CONTRAST, "Contrast", p.contrast, -100.0..=100.0, 1.0, 0, "", |mut s, x| { s.contrast = x; s }))
                    .child(mk(SocketKey::HIGHLIGHTS, "Highlights", p.highlights, -100.0..=100.0, 1.0, 0, "", |mut s, x| { s.highlights = x; s }))
                    .child(mk(SocketKey::SHADOWS, "Shadows", p.shadows, -100.0..=100.0, 1.0, 0, "", |mut s, x| { s.shadows = x; s }))
                    .child(mk(SocketKey::WHITES, "Whites", p.whites, -100.0..=100.0, 1.0, 0, "", |mut s, x| { s.whites = x; s }))
                    .child(mk(SocketKey::BLACKS, "Blacks", p.blacks, -100.0..=100.0, 1.0, 0, "", |mut s, x| { s.blacks = x; s }))
                    .child(strength_field(view, obj_id, p.strength, move |x| {
                        let mut s = p;
                        s.strength = x;
                        NodeParams::Light(s)
                    }));
            }
            NodeParams::WhiteBalance(p) => {
                let p = *p;
                let temp_grad = vec![Color::rgb8(52, 118, 224), Color::rgb8(120, 120, 120), Color::rgb8(232, 198, 62)];
                let tint_grad = vec![Color::rgb8(64, 182, 92), Color::rgb8(120, 120, 120), Color::rgb8(204, 72, 192)];
                let sat_grad = vec![Color::rgb8(100, 100, 100), Color::rgb8(180, 140, 80), Color::rgb8(224, 72, 64)];
                let mk = |key: SocketKey, label: &'static str, val: f32, grad: Vec<Color>, apply: fn(WhiteBalanceParams, f32) -> WhiteBalanceParams| {
                    let eff = effective_scalar_input(doc, obj_id, key, val);
                    let v = view.clone();
                    NodeField::float(key.as_str(), eff, -100.0..=100.0)
                        .label(label)
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .bipolar(true)
                        .signed(true)
                        .track_gradient(grad)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::WhiteBalance(apply(p, next)), true, cx);
                            });
                        })
                };
                card = card
                    .child(mk(SocketKey::TEMPERATURE, "Temp", p.temperature, temp_grad, |mut s, x| { s.temperature = x; s }))
                    .child(mk(SocketKey::TINT, "Tint", p.tint, tint_grad, |mut s, x| { s.tint = x; s }))
                    .child(mk(SocketKey::VIBRANCE, "Vibrance", p.vibrance, sat_grad.clone(), |mut s, x| { s.vibrance = x; s }))
                    .child(mk(SocketKey::SATURATION, "Saturation", p.saturation, sat_grad, |mut s, x| { s.saturation = x; s }))
                    .child(strength_field(view, obj_id, p.strength, move |x| {
                        let mut s = p;
                        s.strength = x;
                        NodeParams::WhiteBalance(s)
                    }));
            }
            NodeParams::ToneCurve(p) => {
                let curve_params = p.clone();
                let ch = curve_params.active_channel;
                let opts = CurveChannel::ALL
                    .iter()
                    .map(|c| SegmentedOption::new(c.label()))
                    .collect();
                let sel_idx = CurveChannel::ALL.iter().position(|c| *c == ch).unwrap_or(0);
                let v_tab = view.clone();
                let cp_tab = curve_params.clone();
                card = card.child(
                    NodeField::segmented("channel", opts, sel_idx)
                        .socket_key(None)
                        .show_label(false)
                        .on_select(move |idx, _, cx| {
                            if let Some(&next_ch) = CurveChannel::ALL.get(idx) {
                                let mut next = cp_tab.clone();
                                next.active_channel = next_ch;
                                v_tab.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ToneCurve(next), false, cx);
                                });
                            }
                        }),
                );

                let color = match ch {
                    CurveChannel::Master => ctx.theme.text.primary,
                    CurveChannel::Red => Color::rgb8(232, 74, 74),
                    CurveChannel::Green => Color::rgb8(72, 198, 102),
                    CurveChannel::Blue => Color::rgb8(82, 138, 245),
                    CurveChannel::Luma => ctx.theme.accent,
                };
                let hist = self
                    .nodes
                    .scope_telemetry
                    .get(&obj_id)
                    .map(|t| histogram_from_telemetry(t, ch));
                let pts = curve_params.channel_points(ch).to_vec();
                let v_ed = view.clone();
                let cp_ed = curve_params.clone();
                let editor = CurveEditor::new(SharedString::from(format!("tone-curve-{}-{}", obj_id.index(), ch.as_str())), pts)
                    .curve_color(color)
                    .histogram(hist)
                    .height(px(148.0 * ui_scale))
                    .theme(scaled_theme.clone())
                    .density(ctx.density)
                    .on_change(move |next_pts, _, cx| {
                        let mut next = cp_ed.clone();
                        *next.channel_points_mut(ch) = next_pts;
                        v_ed.update(cx, |this, cx| {
                            this.set_node_params(obj_id, NodeParams::ToneCurve(next), true, cx);
                        });
                    });
                card = card.child(NodeField::custom("curve_editor", editor));

                let v_rst_ch = view.clone();
                let cp_rst_ch = curve_params.clone();
                let v_rst_all = view.clone();
                let actions = div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .gap(px(4.0 * ui_scale))
                    .child(
                        Button::new("Reset Channel")
                            .id(SharedString::from(format!("tc-rst-ch-{}", obj_id.index())))
                            .small()
                            .ghost()
                            .theme(scaled_theme.clone())
                            .density(ctx.density)
                            .on_click(move |_, cx| {
                                let mut next = cp_rst_ch.clone();
                                *next.channel_points_mut(ch) = default_curve_points();
                                v_rst_ch.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ToneCurve(next), false, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("Reset All")
                            .id(SharedString::from(format!("tc-rst-all-{}", obj_id.index())))
                            .small()
                            .ghost()
                            .theme(scaled_theme.clone())
                            .density(ctx.density)
                            .on_click(move |_, cx| {
                                v_rst_all.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ToneCurve(ToneCurveParams {
                                            active_channel: ch,
                                            ..Default::default()
                                        }),
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    );
                card = card.child(NodeField::custom("curve_actions", actions));
                let cp_str = curve_params;
                card = card.child(strength_field(view, obj_id, cp_str.strength, move |x| {
                    let mut next = cp_str.clone();
                    next.strength = x;
                    NodeParams::ToneCurve(next)
                }));
            }
            NodeParams::BlackAndWhite(p) => {
                let p = *p;
                let vals = p.band_values();
                for band in ColorBand::ALL {
                    let idx = band.index();
                    let rgb = band.swatch_rgb();
                    let c = Color {
                        r: rgb[0],
                        g: rgb[1],
                        b: rgb[2],
                        a: 1.0,
                    };
                    let v = view.clone();
                    card = card.child(
                        NodeField::float(band.as_str(), vals[idx], -200.0..=200.0)
                            .label(band.label())
                            .socket_key(None)
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .bipolar(true)
                            .signed(true)
                            .track_gradient(vec![Color::rgb8(48, 48, 48), c, Color::rgb8(240, 240, 240)])
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                match idx {
                                    0 => s.red = next,
                                    1 => s.orange = next,
                                    2 => s.yellow = next,
                                    3 => s.green = next,
                                    4 => s.aqua = next,
                                    5 => s.blue = next,
                                    6 => s.purple = next,
                                    _ => s.magenta = next,
                                }
                                v.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::BlackAndWhite(s), true, cx);
                                });
                            }),
                    );
                }
                let v_ta = view.clone();
                let v_th = view.clone();
                card = card
                    .child(
                        NodeField::float("tint_amount", p.tint_amount, 0.0..=100.0)
                            .label("Tint")
                            .socket_key(None)
                            .unit("%")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.tint_amount = next;
                                v_ta.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::BlackAndWhite(s), true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::float("tint_hue", p.tint_hue, 0.0..=360.0)
                            .label("Tint Hue")
                            .socket_key(None)
                            .unit("°")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .track_gradient(vec![
                                Color::rgb8(230, 56, 56),
                                Color::rgb8(235, 200, 52),
                                Color::rgb8(64, 204, 88),
                                Color::rgb8(54, 188, 224),
                                Color::rgb8(72, 92, 232),
                                Color::rgb8(216, 68, 210),
                                Color::rgb8(230, 56, 56),
                            ])
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.tint_hue = next;
                                v_th.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::BlackAndWhite(s), true, cx);
                                });
                            }),
                    )
                    .child(strength_field(view, obj_id, p.strength, move |x| {
                        let mut s = p;
                        s.strength = x;
                        NodeParams::BlackAndWhite(s)
                    }));
            }
            NodeParams::ColorCalibration(p) => {
                let p = *p;
                let tint_grad = vec![Color::rgb8(64, 182, 92), Color::rgb8(120, 120, 120), Color::rgb8(204, 72, 192)];
                let mk = |key: &'static str, label: &'static str, val: f32, grad: Vec<Color>, apply: fn(ColorCalibrationParams, f32) -> ColorCalibrationParams| {
                    let v = view.clone();
                    NodeField::float(key, val, -100.0..=100.0)
                        .label(label)
                        .socket_key(None)
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .bipolar(true)
                        .signed(true)
                        .track_gradient(grad)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::ColorCalibration(apply(p, next)), true, cx);
                            });
                        })
                };
                card = card
                    .child(mk("shadow_tint", "Shadow Tint", p.shadow_tint, tint_grad, |mut s, x| { s.shadow_tint = x; s }))
                    .child(mk("red_hue", "Red Hue", p.red_hue, vec![Color::rgb8(210, 56, 130), Color::rgb8(230, 62, 52), Color::rgb8(235, 160, 48)], |mut s, x| { s.red_hue = x; s }))
                    .child(mk("red_sat", "Red Sat", p.red_sat, vec![Color::rgb8(110, 110, 110), Color::rgb8(230, 62, 52)], |mut s, x| { s.red_sat = x; s }))
                    .child(mk("green_hue", "Green Hue", p.green_hue, vec![Color::rgb8(220, 210, 56), Color::rgb8(64, 196, 88), Color::rgb8(54, 196, 180)], |mut s, x| { s.green_hue = x; s }))
                    .child(mk("green_sat", "Green Sat", p.green_sat, vec![Color::rgb8(110, 110, 110), Color::rgb8(64, 196, 88)], |mut s, x| { s.green_sat = x; s }))
                    .child(mk("blue_hue", "Blue Hue", p.blue_hue, vec![Color::rgb8(54, 188, 224), Color::rgb8(66, 112, 240), Color::rgb8(152, 74, 232)], |mut s, x| { s.blue_hue = x; s }))
                    .child(mk("blue_sat", "Blue Sat", p.blue_sat, vec![Color::rgb8(110, 110, 110), Color::rgb8(66, 112, 240)], |mut s, x| { s.blue_sat = x; s }))
                    .child(strength_field(view, obj_id, p.strength, move |x| {
                        let mut s = p;
                        s.strength = x;
                        NodeParams::ColorCalibration(s)
                    }));
            }
            _ => {}
        }
        card
    }
}
