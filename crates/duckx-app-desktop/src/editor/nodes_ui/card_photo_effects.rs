//! NodeCard parameter builders for detail, optical, geometry, mask, and scopes photo nodes:
//! `Presence`, `Vignette`, `FilmGrain`, `Glow`, `Sharpen`, `Denoise`, `Lut3d`,
//! `CropStraighten`, `LensCorrection`, `Offset`, `PhotoMask`, and `Scopes`.

use duckx_core::{
    CropAspect, LutInterpolation, NodeParams, OffsetWrapMode, PhotoMaskMode, ScopeMode, SocketKey,
};
use gpui::SharedString;
use gpui_duckx::{Color, FrameTier, NodeCard, NodeField, NodeFileFilter, SegmentedOption};

use super::{Editor, NodeCardParamCtx, effective_scalar_input, enum_dropdown_options};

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
                let med_pad = scaled_theme.frame.padding(FrameTier::Medium);
                let inner_w = (ctx.card_width * ctx.zoom - 4.0 * med_pad - 2.0).max(24.0);
                let scope_box = super::scope_view::build_scopes_view(
                    p.mode,
                    tel,
                    inner_w,
                    ui_scale,
                    ctx.zoom,
                    &scaled_theme,
                    ctx.density,
                );
                card = card.child(NodeField::custom("scope_view", scope_box));
            }
            _ => {}
        }
        card
    }
}
