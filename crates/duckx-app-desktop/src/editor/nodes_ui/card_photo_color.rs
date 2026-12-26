//! NodeCard parameter builders for color grading photo nodes:
//! `ColorMixer` (8-band selective HSL) and `ColorGrading` (3-way + Global color wheels).

use duckx_core::{
    ColorBand, ColorBandAdjust, ColorGradingParams, ColorMixerParams, ColorWheelAdjust,
    GradingWheelView, NodeParams, SocketKey,
};
use gpui::prelude::*;
use gpui::{
    InteractiveElement, MouseButton, ParentElement, SharedString, Styled, div, px,
};
use gpui_duckx::{
    Button, Color, ColorWheel, FrameTier, NodeCard, NodeField, SegmentedOption,
    Text as UiText, Tooltip, to_hsla,
};

use super::{Editor, NodeCardParamCtx, effective_scalar_input};

fn band_color(band: ColorBand) -> Color {
    let rgb = band.swatch_rgb();
    Color {
        r: rgb[0],
        g: rgb[1],
        b: rgb[2],
        a: 1.0,
    }
}

fn wheel_slot(p: &ColorGradingParams, view: GradingWheelView) -> ColorWheelAdjust {
    match view {
        GradingWheelView::Shadows => p.shadows,
        GradingWheelView::Midtones => p.midtones,
        GradingWheelView::Highlights => p.highlights,
        GradingWheelView::Global | GradingWheelView::ThreeWay => p.global,
    }
}

fn set_wheel_slot(p: &mut ColorGradingParams, view: GradingWheelView, w: ColorWheelAdjust) {
    match view {
        GradingWheelView::Shadows => p.shadows = w,
        GradingWheelView::Midtones => p.midtones = w,
        GradingWheelView::Highlights => p.highlights = w,
        GradingWheelView::Global | GradingWheelView::ThreeWay => p.global = w,
    }
}

impl Editor {
    pub(super) fn populate_node_card_photo_color(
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
        let med_pad = scaled_theme.frame.padding(FrameTier::Medium);
        let inner_w = (ctx.card_width * ctx.zoom - 4.0 * med_pad - 2.0).max(24.0);

        match &node.params {
            NodeParams::ColorMixer(p) => {
                let p = *p;
                let active = p.active_band;
                let min_swatch = (14.0 * ui_scale).max(12.0);
                let swatch_d = (20.0 * ui_scale)
                    .min(
                        ((inner_w - 7.0 * (3.0 * ctx.zoom).max(1.0)) / 8.0)
                            .floor()
                            .max(min_swatch),
                    )
                    .max(min_swatch);
                let dot_d = (swatch_d * 0.3).clamp(3.0, 8.0);
                let mut band_row = div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px((2.0 * ui_scale).max(1.0)))
                    .py(px(2.0 * ui_scale));

                for band in ColorBand::ALL {
                    let is_active = band == active;
                    let is_modified = !p.bands[band.index()].is_zero();
                    let col = band_color(band);
                    let tip_label = SharedString::from(band.label());
                    let tip_theme = ctx.theme.clone();
                    let tip_density = ctx.density;
                    let v = view.clone();
                    let btn = div()
                        .id(SharedString::from(format!(
                            "cm-{}-{}",
                            obj_id.index(),
                            band.as_str()
                        )))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(3.0 * ui_scale))
                        .cursor_pointer()
                        .tooltip(move |_, cx| {
                            Tooltip::new(tip_label.clone())
                                .theme(tip_theme.clone())
                                .density(tip_density)
                                .into_view(cx)
                        })
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            let mut next = p;
                            next.active_band = band;
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::ColorMixer(next), false, cx);
                            });
                        })
                        .child(
                            div()
                                .w(px(swatch_d))
                                .h(px(swatch_d))
                                .rounded_full()
                                .border_2()
                                .border_color(to_hsla(col))
                                .when(is_active, |d| d.bg(to_hsla(col)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(is_active, |d| {
                                    d.child(
                                        div()
                                            .w(px(dot_d))
                                            .h(px(dot_d))
                                            .rounded_full()
                                            .bg(to_hsla(Color::rgb8(255, 255, 255))),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .w(px(4.0 * ui_scale))
                                .h(px(4.0 * ui_scale))
                                .rounded_full()
                                .bg(to_hsla(if is_modified {
                                    ctx.theme.text.primary
                                } else {
                                    Color::TRANSPARENT
                                })),
                        );
                    band_row = band_row.child(btn);
                }

                let active_label = div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0 * ui_scale))
                    .child(
                        div()
                            .w(px(8.0 * ui_scale))
                            .h(px(8.0 * ui_scale))
                            .rounded_full()
                            .bg(to_hsla(band_color(active))),
                    )
                    .child(
                        UiText::new(active.label())
                            .xs()
                            .medium()
                            .theme(scaled_theme.clone()),
                    );

                card = card
                    .child(NodeField::custom("mixer_bands", band_row))
                    .child(NodeField::custom("mixer_active_band", active_label));

                let cur = p.bands[active.index()];
                let prev_b = ColorBand::ALL[(active.index() + 7) % 8];
                let next_b = ColorBand::ALL[(active.index() + 1) % 8];
                let active_c = band_color(active);
                let hue_grad = vec![band_color(prev_b), active_c, band_color(next_b)];
                let sat_grad = vec![Color::rgb8(110, 110, 110), active_c];
                let lum_grad = vec![Color::rgb8(24, 24, 24), active_c, Color::rgb8(240, 240, 240)];

                let vh = view.clone();
                let vs = view.clone();
                let vl = view.clone();
                card = card
                    .child(
                        NodeField::float("hue", cur.hue, -100.0..=100.0)
                            .label("Hue")
                            .socket_key(None)
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .bipolar(true)
                            .signed(true)
                            .track_gradient(hue_grad)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.bands[active.index()].hue = next;
                                vh.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ColorMixer(s), true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::float("saturation", cur.saturation, -100.0..=100.0)
                            .label("Saturation")
                            .socket_key(None)
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .bipolar(true)
                            .signed(true)
                            .track_gradient(sat_grad)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.bands[active.index()].saturation = next;
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ColorMixer(s), true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::float("luminance", cur.luminance, -100.0..=100.0)
                            .label("Luminance")
                            .socket_key(None)
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .bipolar(true)
                            .signed(true)
                            .track_gradient(lum_grad)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.bands[active.index()].luminance = next;
                                vl.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ColorMixer(s), true, cx);
                                });
                            }),
                    );

                let v_rb = view.clone();
                let v_ra = view.clone();
                let actions = div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .child(
                        Button::new("Reset Band")
                            .id(SharedString::from(format!("cm-rb-{}", obj_id.index())))
                            .small()
                            .ghost()
                            .theme(scaled_theme.clone())
                            .density(ctx.density)
                            .on_click(move |_, cx| {
                                let mut s = p;
                                s.bands[active.index()] = ColorBandAdjust::default();
                                v_rb.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ColorMixer(s), false, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("Reset All")
                            .id(SharedString::from(format!("cm-ra-{}", obj_id.index())))
                            .small()
                            .ghost()
                            .theme(scaled_theme.clone())
                            .density(ctx.density)
                            .on_click(move |_, cx| {
                                v_ra.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ColorMixer(ColorMixerParams {
                                            active_band: active,
                                            ..Default::default()
                                        }),
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    );
                card = card.child(NodeField::custom("mixer_actions", actions));

                let vs_str = view.clone();
                let eff_str = effective_scalar_input(doc, obj_id, SocketKey::STRENGTH, p.strength);
                card = card.child(
                    NodeField::float(SocketKey::STRENGTH.as_str(), eff_str, 0.0..=100.0)
                        .label("Strength")
                        .unit("%")
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            let mut s = p;
                            s.strength = next;
                            vs_str.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::ColorMixer(s), true, cx);
                            });
                        }),
                );
            }
            NodeParams::ColorGrading(p) => {
                let p = *p;
                let opts = GradingWheelView::ALL
                    .iter()
                    .map(|m| match m {
                        GradingWheelView::ThreeWay => {
                            SegmentedOption::new("3-Way").tooltip("3-Way Wheels")
                        }
                        GradingWheelView::Shadows => {
                            SegmentedOption::new("Shad").tooltip("Shadows")
                        }
                        GradingWheelView::Midtones => {
                            SegmentedOption::new("Mid").tooltip("Midtones")
                        }
                        GradingWheelView::Highlights => {
                            SegmentedOption::new("High").tooltip("Highlights")
                        }
                        GradingWheelView::Global => {
                            SegmentedOption::new("Global").tooltip("Global")
                        }
                    })
                    .collect();
                let sel_idx = GradingWheelView::ALL
                    .iter()
                    .position(|m| *m == p.view_mode)
                    .unwrap_or(0);
                let v_mode = view.clone();
                card = card.child(
                    NodeField::segmented("view_mode", opts, sel_idx)
                        .socket_key(None)
                        .show_label(false)
                        .on_select(move |idx, _, cx| {
                            if let Some(&next_mode) = GradingWheelView::ALL.get(idx) {
                                let mut s = p;
                                s.view_mode = next_mode;
                                v_mode.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ColorGrading(s), false, cx);
                                });
                            }
                        }),
                );

                if p.view_mode == GradingWheelView::ThreeWay {
                    let wheel_gap = (6.0 * ctx.zoom).clamp(2.0, 12.0);
                    let max_wheel_d = ((inner_w - 2.0 * wheel_gap) / 3.0).floor().max(12.0);
                    let wheel_d = (80.0 * ui_scale).min(max_wheel_d).max(12.0);
                    let mk_w = |slot: GradingWheelView, title: &'static str, adj: ColorWheelAdjust| {
                        let v = view.clone();
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                ColorWheel::new(
                                    SharedString::from(format!(
                                        "cg-{}-{}",
                                        obj_id.index(),
                                        slot.as_str()
                                    )),
                                    adj.hue,
                                    adj.saturation,
                                )
                                .size(px(wheel_d))
                                .title(title)
                                .theme(scaled_theme.clone())
                                .density(ctx.density)
                                .on_change(move |(h, s), _, cx| {
                                    let mut next = p;
                                    let mut w = wheel_slot(&next, slot);
                                    w.hue = h;
                                    w.saturation = s;
                                    set_wheel_slot(&mut next, slot, w);
                                    v.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            NodeParams::ColorGrading(next),
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                            )
                    };
                    let row = div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(wheel_gap))
                        .py(px(4.0 * ui_scale))
                        .child(mk_w(GradingWheelView::Shadows, "Shadows", p.shadows))
                        .child(mk_w(GradingWheelView::Midtones, "Midtones", p.midtones))
                        .child(mk_w(GradingWheelView::Highlights, "Highlights", p.highlights));
                    card = card.child(NodeField::custom("wheels_3way", row));
                } else {
                    let slot = p.view_mode;
                    let adj = wheel_slot(&p, slot);
                    let single_d = (142.0 * ui_scale)
                        .min((inner_w - 8.0 * ctx.zoom).floor().max(16.0))
                        .max(16.0);
                    let v_w = view.clone();
                    let v_eye = view.clone();
                    let wheel = ColorWheel::new(
                        SharedString::from(format!("cg-single-{}-{}", obj_id.index(), slot.as_str())),
                        adj.hue,
                        adj.saturation,
                    )
                    .size(px(single_d))
                    .title(slot.label())
                    .disabled(!adj.enabled)
                    .theme(scaled_theme.clone())
                    .density(ctx.density)
                    .on_change(move |(h, s), _, cx| {
                        let mut next = p;
                        let mut w = wheel_slot(&next, slot);
                        w.hue = h;
                        w.saturation = s;
                        set_wheel_slot(&mut next, slot, w);
                        v_w.update(cx, |this, cx| {
                            this.set_node_params(obj_id, NodeParams::ColorGrading(next), true, cx);
                        });
                    });
                    let eye = Button::icon_square(if adj.enabled { "eye" } else { "eye-off" })
                        .id(SharedString::from(format!("cg-eye-{}", obj_id.index())))
                        .small()
                        .ghost()
                        .tooltip("Toggle this color wheel")
                        .theme(scaled_theme.clone())
                        .density(ctx.density)
                        .on_click(move |_, cx| {
                            let mut next = p;
                            let mut w = wheel_slot(&next, slot);
                            w.enabled = !w.enabled;
                            set_wheel_slot(&mut next, slot, w);
                            v_eye.update(cx, |this, cx| {
                                this.set_node_params(obj_id, NodeParams::ColorGrading(next), false, cx);
                            });
                        });
                    let wrap = div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .justify_center()
                        .py(px(2.0 * ui_scale))
                        .child(wheel)
                        .child(div().absolute().top_0().right_0().child(eye));
                    card = card.child(NodeField::custom("wheel_single", wrap));

                    let v_lum = view.clone();
                    card = card.child(
                        NodeField::float("wheel_lum", adj.luminance, -100.0..=100.0)
                            .label("Luminance")
                            .socket_key(None)
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .bipolar(true)
                            .signed(true)
                            .on_change(move |next_l, _, cx| {
                                let mut next = p;
                                let mut w = wheel_slot(&next, slot);
                                w.luminance = next_l;
                                set_wheel_slot(&mut next, slot, w);
                                v_lum.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ColorGrading(next), true, cx);
                                });
                            }),
                    );
                }

                let v_bl = view.clone();
                let v_ba = view.clone();
                let v_st = view.clone();
                let eff_bl = effective_scalar_input(doc, obj_id, SocketKey::BLENDING, p.blending);
                let eff_ba = effective_scalar_input(doc, obj_id, SocketKey::BALANCE, p.balance);
                let eff_st = effective_scalar_input(doc, obj_id, SocketKey::STRENGTH, p.strength);
                card = card
                    .child(
                        NodeField::float(SocketKey::BLENDING.as_str(), eff_bl, 0.0..=100.0)
                            .label("Blending")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.blending = next;
                                v_bl.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ColorGrading(s), true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::BALANCE.as_str(), eff_ba, -100.0..=100.0)
                            .label("Balance")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .bipolar(true)
                            .signed(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.balance = next;
                                v_ba.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ColorGrading(s), true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::STRENGTH.as_str(), eff_st, 0.0..=100.0)
                            .label("Strength")
                            .unit("%")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                let mut s = p;
                                s.strength = next;
                                v_st.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, NodeParams::ColorGrading(s), true, cx);
                                });
                            }),
                    );
            }
            _ => {}
        }
        card
    }
}
