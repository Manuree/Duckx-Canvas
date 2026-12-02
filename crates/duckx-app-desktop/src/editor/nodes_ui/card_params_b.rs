use super::*;

impl Editor {
    pub(super) fn populate_node_card_params_b(
        &self,
        mut card: NodeCard,
        ctx: &NodeCardParamCtx<'_>,
    ) -> NodeCard {
        let obj_id = ctx.obj_id;
        let node = ctx.node;
        let doc = ctx.doc;
        let view = ctx.view;
        match &node.params {
            NodeParams::RgbColor { r, g, b } => {
                let (r, g, b) = (*r, *g, *b);
                let eff_r = effective_scalar_input(doc, obj_id, SocketKey::R, r);
                let eff_g = effective_scalar_input(doc, obj_id, SocketKey::G, g);
                let eff_b = effective_scalar_input(doc, obj_id, SocketKey::BL, b);
                let v_r = view.clone();
                let v_g = view.clone();
                let v_b = view.clone();
                card = card
                    .child(
                        NodeField::float(SocketKey::R.as_str(), eff_r, 0.0..=255.0)
                            .label("R")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                v_r.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::RgbColor { r: next, g, b },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::G.as_str(), eff_g, 0.0..=255.0)
                            .label("G")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                v_g.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::RgbColor { r, g: next, b },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::BL.as_str(), eff_b, 0.0..=255.0)
                            .label("B")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                v_b.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::RgbColor { r, g, b: next },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::Channels {
                mode,
                custom_channels,
            } => {
                let mode = *mode;
                let custom = custom_channels.clone();
                let idx = ChannelMode::ALL
                    .iter()
                    .position(|m| *m == mode)
                    .unwrap_or(0);
                let v = view.clone();
                let custom_for_mode = custom.clone();
                card = card.child(
                    NodeField::segmented(
                        "mode",
                        ChannelMode::ALL
                            .iter()
                            .map(|m| SegmentedOption::new(m.label()))
                            .collect(),
                        idx,
                    )
                    .label("Mode")
                    .show_label(false)
                    .on_select(move |next_idx, _, cx| {
                        if let Some(&next_mode) = ChannelMode::ALL.get(next_idx) {
                            let next_custom = custom_for_mode.clone();
                            v.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::Channels {
                                        mode: next_mode,
                                        custom_channels: next_custom,
                                    },
                                    false,
                                    cx,
                                );
                            });
                        }
                    }),
                );

                for (ch_idx, ch_name) in custom.iter().enumerate() {
                    let vn = view.clone();
                    let vd = view.clone();
                    let custom_for_rename = custom.clone();
                    card = card.child(
                        NodeField::row(format!("ch-row-{ch_idx}"))
                            .child(
                                NodeField::string(format!("ch-name-{ch_idx}"), ch_name.clone())
                                    .show_label(false)
                                    .placeholder(default_custom_channel_name(ch_idx))
                                    .max_len(MAX_CUSTOM_CHANNEL_NAME_LEN)
                                    .on_change(move |next_name, _, cx| {
                                        let mut next_custom = custom_for_rename.clone();
                                        if let Some(slot) = next_custom.get_mut(ch_idx) {
                                            *slot = next_name;
                                        }
                                        vn.update(cx, |this, cx| {
                                            this.set_node_params(
                                                obj_id,
                                                NodeParams::Channels {
                                                    mode,
                                                    custom_channels: next_custom,
                                                },
                                                true,
                                                cx,
                                            );
                                        });
                                    }),
                            )
                            .fixed_child(
                                NodeField::button(format!("ch-del-{ch_idx}"), "Remove")
                                    .icon("x")
                                    .icon_only(true)
                                    .fill_width(false)
                                    .tooltip("Remove custom channel")
                                    .on_click(move |_, cx| {
                                        vd.update(cx, |this, cx| {
                                            this.remove_node_custom_channel(obj_id, ch_idx, cx);
                                        });
                                    }),
                            ),
                    );
                }

                let va = view.clone();
                let custom_for_add = custom.clone();
                let at_limit = custom.len() >= MAX_CUSTOM_CHANNELS;
                card = card.child(
                    NodeField::button("ch-add", "Add Channel")
                        .icon("plus")
                        .disabled(at_limit)
                        .tooltip("Add custom channel (saved in TIFF / EXR)")
                        .on_click(move |_, cx| {
                            let mut next_custom = custom_for_add.clone();
                            if next_custom.len() >= MAX_CUSTOM_CHANNELS {
                                return;
                            }
                            next_custom.push(next_custom_channel_name(&next_custom));
                            va.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::Channels {
                                        mode,
                                        custom_channels: next_custom,
                                    },
                                    false,
                                    cx,
                                );
                            });
                        }),
                );
            }
            NodeParams::Hsl {
                hue,
                saturation,
                lightness,
            } => {
                let (hue, saturation, lightness) = (*hue, *saturation, *lightness);
                let eff_h = effective_scalar_input(doc, obj_id, SocketKey::HUE, hue);
                let eff_s = effective_scalar_input(doc, obj_id, SocketKey::SATURATION, saturation);
                let eff_l = effective_scalar_input(doc, obj_id, SocketKey::LIGHTNESS, lightness);
                let vh = view.clone();
                let vs = view.clone();
                let vl = view.clone();
                card = card
                    .child(
                        NodeField::float(SocketKey::HUE.as_str(), eff_h, -180.0..=180.0)
                            .label("Hue")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vh.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Hsl {
                                            hue: next,
                                            saturation,
                                            lightness,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::SATURATION.as_str(), eff_s, -100.0..=100.0)
                            .label("Sat")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Hsl {
                                            hue,
                                            saturation: next,
                                            lightness,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::LIGHTNESS.as_str(), eff_l, -100.0..=100.0)
                            .label("Light")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vl.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Hsl {
                                            hue,
                                            saturation,
                                            lightness: next,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::Threshold { threshold } => {
                let threshold = *threshold;
                let eff = effective_scalar_input(doc, obj_id, SocketKey::THRESHOLD, threshold);
                let v = view.clone();
                card = card.child(
                    NodeField::float(SocketKey::THRESHOLD.as_str(), eff, 0.0..=255.0)
                        .label("Threshold")
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::Threshold { threshold: next },
                                    true,
                                    cx,
                                );
                            });
                        }),
                );
            }
            NodeParams::Filters { filter, radius } => {
                let (filter, radius) = (*filter, *radius);
                let eff_r = effective_scalar_input(doc, obj_id, SocketKey::RADIUS, radius);
                let vf = view.clone();
                let vr = view.clone();
                card = card
                    .child(
                        NodeField::dropdown_options(
                            "filter",
                            enum_dropdown_options(&FilterMode::ALL, |m| m.as_str(), |m| m.label()),
                            Some(SharedString::from(filter.as_str())),
                        )
                        .label("Filter")
                        .on_select(move |val, _, cx| {
                            if let Some(next_f) = FilterMode::parse(val.as_ref()) {
                                vf.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Filters {
                                            filter: next_f,
                                            radius,
                                        },
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::RADIUS.as_str(), eff_r, 0.0..=64.0)
                            .label("Radius")
                            .step(0.5)
                            .precision(1)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vr.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Filters {
                                            filter,
                                            radius: next,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::ResizeImage {
                filter,
                fit,
                width,
                height,
                scale,
                long_edge,
                lock_ratio,
            } => {
                let (filter, fit, width, height, scale, long_edge, lock_ratio) = (
                    *filter,
                    *fit,
                    *width,
                    *height,
                    *scale,
                    *long_edge,
                    *lock_ratio,
                );
                let w_driven = doc.connection_to_input(obj_id, SocketKey::WIDTH).is_some();
                let h_driven = doc.connection_to_input(obj_id, SocketKey::HEIGHT).is_some();
                let base_w = w_driven.then(|| {
                    effective_scalar_input(doc, obj_id, SocketKey::WIDTH, width as f32)
                        .round()
                        .clamp(1.0, 16_384.0) as u32
                });
                let base_h = h_driven.then(|| {
                    effective_scalar_input(doc, obj_id, SocketKey::HEIGHT, height as f32)
                        .round()
                        .clamp(1.0, 16_384.0) as u32
                });
                let aspect = if lock_ratio {
                    match (base_w, base_h) {
                        (Some(bw), Some(bh)) => (bw, bh),
                        _ => (width, height),
                    }
                } else {
                    (width, height)
                };
                let vf = view.clone();
                let vfit = view.clone();
                let vw = view.clone();
                let vh = view.clone();
                let vl = view.clone();
                let vs = view.clone();
                let ve = view.clone();
                card = card.child(
                    NodeField::dropdown_options(
                        "filter",
                        enum_dropdown_options(&ResizeFilter::ALL, |m| m.as_str(), |m| m.label()),
                        Some(SharedString::from(filter.as_str())),
                    )
                    .label("Filter")
                    .on_select(move |val, _, cx| {
                        if let Some(next_f) = ResizeFilter::parse(val.as_ref()) {
                            vf.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    resize_image_params(
                                        next_f, fit, width, height, scale, long_edge, lock_ratio,
                                    ),
                                    false,
                                    cx,
                                );
                            });
                        }
                    }),
                );
                card = card.child(
                    NodeField::dropdown_options(
                        "fit",
                        enum_dropdown_options(&ResizeFit::ALL, |m| m.as_str(), |m| m.label()),
                        Some(SharedString::from(fit.as_str())),
                    )
                    .label("Fit")
                    .tooltip("Pixels types W and H. Scale and Long edge use the connected base.")
                    .on_select(move |val, _, cx| {
                        if let Some(next_fit) = ResizeFit::parse(val.as_ref()) {
                            vfit.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    resize_image_params(
                                        filter, next_fit, width, height, scale, long_edge,
                                        lock_ratio,
                                    ),
                                    false,
                                    cx,
                                );
                            });
                        }
                    }),
                );
                if w_driven || h_driven {
                    let base_text = match (base_w, base_h) {
                        (Some(w), Some(h)) => format!("{w} × {h}"),
                        (Some(w), None) => format!("W {w}"),
                        (None, Some(h)) => format!("H {h}"),
                        (None, None) => String::new(),
                    };
                    if !base_text.is_empty() {
                        card = card.child(
                            NodeField::display("base", base_text)
                                .label("Base")
                                .mono(true),
                        );
                    }
                }
                match fit {
                    ResizeFit::Pixels => {
                        card = card.child(
                            NodeField::row("size")
                                .child(
                                    NodeField::int("out-w", width as i32, 1..=16384)
                                        .label("W")
                                        .tooltip("Output width in pixels")
                                        .on_change(move |next, _, cx| {
                                            let (next_w, next_h) = NodeParams::apply_locked_resize(
                                                aspect.0,
                                                aspect.1,
                                                lock_ratio,
                                                true,
                                                next.max(1) as u32,
                                            );
                                            vw.update(cx, |this, cx| {
                                                this.set_node_params(
                                                    obj_id,
                                                    resize_image_params(
                                                        filter, fit, next_w, next_h, scale,
                                                        long_edge, lock_ratio,
                                                    ),
                                                    true,
                                                    cx,
                                                );
                                            });
                                        }),
                                )
                                .fixed_child(
                                    NodeField::button("lock_ratio", "Lock ratio")
                                        .icon(if lock_ratio { "link" } else { "unlink" })
                                        .icon_only(true)
                                        .fill_width(false)
                                        .selected(lock_ratio)
                                        .tooltip(if lock_ratio {
                                            "Unlock ratio"
                                        } else {
                                            "Lock ratio"
                                        })
                                        .on_click(move |_, cx| {
                                            vl.update(cx, |this, cx| {
                                                this.set_node_params(
                                                    obj_id,
                                                    resize_image_params(
                                                        filter,
                                                        fit,
                                                        width,
                                                        height,
                                                        scale,
                                                        long_edge,
                                                        !lock_ratio,
                                                    ),
                                                    false,
                                                    cx,
                                                );
                                            });
                                        }),
                                )
                                .child(
                                    NodeField::int("out-h", height as i32, 1..=16384)
                                        .label("H")
                                        .tooltip("Output height in pixels")
                                        .on_change(move |next, _, cx| {
                                            let (next_w, next_h) = NodeParams::apply_locked_resize(
                                                aspect.0,
                                                aspect.1,
                                                lock_ratio,
                                                false,
                                                next.max(1) as u32,
                                            );
                                            vh.update(cx, |this, cx| {
                                                this.set_node_params(
                                                    obj_id,
                                                    resize_image_params(
                                                        filter, fit, next_w, next_h, scale,
                                                        long_edge, lock_ratio,
                                                    ),
                                                    true,
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                        );
                    }
                    ResizeFit::Scale => {
                        card = card.child(
                            NodeField::float("scale", scale, 1.0..=1000.0)
                                .label("Scale")
                                .step(1.0)
                                .precision(0)
                                .unit("%")
                                .tooltip("Percent of the base size")
                                .on_change(move |next, _, cx| {
                                    vs.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            resize_image_params(
                                                filter, fit, width, height, next, long_edge,
                                                lock_ratio,
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                        );
                    }
                    ResizeFit::LongEdge => {
                        card = card.child(
                            NodeField::int("long-edge", long_edge as i32, 1..=16384)
                                .label("Edge")
                                .tooltip("Long side of the output, in pixels")
                                .on_change(move |next, _, cx| {
                                    ve.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            resize_image_params(
                                                filter,
                                                fit,
                                                width,
                                                height,
                                                scale,
                                                next.max(1) as u32,
                                                lock_ratio,
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                        );
                    }
                }
                if let (Some(bw), Some(bh)) = (base_w, base_h)
                    && !matches!(fit, ResizeFit::Pixels)
                {
                    let (out_w, out_h) = fit.output_size(width, height, scale, long_edge, bw, bh);
                    card = card.child(
                        NodeField::display("out", format!("{out_w} × {out_h}"))
                            .label("Out")
                            .mono(true),
                    );
                }
            }
            NodeParams::BlendingEffect { mode, opacity } => {
                let (mode, opacity) = (*mode, *opacity);
                let eff_op = effective_scalar_input(doc, obj_id, SocketKey::OPACITY, opacity);
                let vm = view.clone();
                let vo = view.clone();
                card = card
                    .child(
                        NodeField::dropdown_options(
                            "blend",
                            enum_dropdown_options(&BlendMode::ALL, |m| m.as_str(), |m| m.label()),
                            Some(SharedString::from(mode.as_str())),
                        )
                        .label("Mode")
                        .on_select(move |val, _, cx| {
                            if let Some(next_m) = BlendMode::parse(val.as_ref()) {
                                vm.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::BlendingEffect {
                                            mode: next_m,
                                            opacity,
                                        },
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::OPACITY.as_str(), eff_op, 0.0..=100.0)
                            .label("Opacity")
                            .tooltip("Opacity")
                            .tooltip_description(
                                "A connected image replaces this percent. White is fully on, black and transparent are off.",
                            )
                            .unit("%")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vo.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::BlendingEffect {
                                            mode,
                                            opacity: next,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::Mix { factor } => {
                let factor = *factor;
                let eff = effective_scalar_input(doc, obj_id, SocketKey::FACTOR, factor);
                let v = view.clone();
                card = card.child(
                    NodeField::float(SocketKey::FACTOR.as_str(), eff, 0.0..=100.0)
                        .label("Factor")
                        .tooltip("Factor")
                        .tooltip_description(
                            "A connected image replaces this percent. White is fully on, black and transparent are off.",
                        )
                        .unit("%")
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::Mix { factor: next },
                                    true,
                                    cx,
                                );
                            });
                        }),
                );
            }
            NodeParams::Transform {
                x,
                y,
                rotation,
                scale,
            } => {
                let (x, y, rotation, scale) = (*x, *y, *rotation, *scale);
                let eff_x = effective_scalar_input(doc, obj_id, SocketKey::X, x);
                let eff_y = effective_scalar_input(doc, obj_id, SocketKey::Y, y);
                let eff_rot = effective_scalar_input(doc, obj_id, SocketKey::ROTATION, rotation);
                let eff_scale = effective_scalar_input(doc, obj_id, SocketKey::SCALE, scale);
                let vx = view.clone();
                let vy = view.clone();
                let vr = view.clone();
                let vs = view.clone();
                card = card
                    .child(
                        NodeField::float(SocketKey::X.as_str(), eff_x, -16_384.0..=16_384.0)
                            .label("X")
                            .step(1.0)
                            .precision(1)
                            .on_change(move |next, _, cx| {
                                vx.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Transform {
                                            x: next,
                                            y,
                                            rotation,
                                            scale,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::Y.as_str(), eff_y, -16_384.0..=16_384.0)
                            .label("Y")
                            .step(1.0)
                            .precision(1)
                            .on_change(move |next, _, cx| {
                                vy.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Transform {
                                            x,
                                            y: next,
                                            rotation,
                                            scale,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::ROTATION.as_str(), eff_rot, -3_600.0..=3_600.0)
                            .label("Rotation")
                            .unit("°")
                            .step(1.0)
                            .precision(1)
                            .on_change(move |next, _, cx| {
                                vr.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Transform {
                                            x,
                                            y,
                                            rotation: next,
                                            scale,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::SCALE.as_str(), eff_scale, 0.01..=64.0)
                            .label("Scale")
                            .step(0.1)
                            .precision(2)
                            .on_change(move |next, _, cx| {
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Transform {
                                            x,
                                            y,
                                            rotation,
                                            scale: next,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::VectorXy { mode, x, y } => {
                let (mode, x, y) = (*mode, *x, *y);
                let eff_x = effective_scalar_input(doc, obj_id, SocketKey::X, x);
                let eff_y = effective_scalar_input(doc, obj_id, SocketKey::Y, y);
                let summary = match mode {
                    VectorXyMode::Separate => {
                        let xs = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::X));
                        let ys = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::Y));
                        format!("{xs}, {ys}")
                    }
                    VectorXyMode::Combine => {
                        scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::VECTOR))
                    }
                };
                let idx = VectorXyMode::ALL
                    .iter()
                    .position(|m| *m == mode)
                    .unwrap_or(0);
                let vm = view.clone();
                let vx = view.clone();
                let vy = view.clone();
                card = card
                    .child(
                        NodeField::segmented(
                            "mode",
                            VectorXyMode::ALL
                                .iter()
                                .map(|m| SegmentedOption::new(m.label()))
                                .collect(),
                            idx,
                        )
                        .label("Mode")
                        .show_label(false)
                        .on_select(move |next_idx, _, cx| {
                            if let Some(&next_mode) = VectorXyMode::ALL.get(next_idx) {
                                vm.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::VectorXy {
                                            mode: next_mode,
                                            x,
                                            y,
                                        },
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::X.as_str(), eff_x, -10000.0..=10000.0)
                            .label("X")
                            .step(1.0)
                            .precision(2)
                            .on_change(move |next, _, cx| {
                                vx.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::VectorXy { mode, x: next, y },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::Y.as_str(), eff_y, -10000.0..=10000.0)
                            .label("Y")
                            .step(1.0)
                            .precision(2)
                            .on_change(move |next, _, cx| {
                                vy.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::VectorXy { mode, x, y: next },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(NodeField::display("out", summary).label("Out"));
            }
            NodeParams::Sum => {
                let text = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::SUM));
                card = card.child(
                    NodeField::display("sum", text)
                        .label("Sum")
                        .socket_type(SocketTypeUi::Number),
                );
            }
            NodeParams::Logic { op, a, b } => {
                let (op, a, b) = (*op, *a, *b);
                let idx = LogicOp::ALL.iter().position(|m| *m == op).unwrap_or(0);
                let evaluated =
                    scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::RESULT));
                let vo = view.clone();
                let va = view.clone();
                let vb = view.clone();
                card = card
                    .child(
                        NodeField::segmented(
                            "op",
                            LogicOp::ALL
                                .iter()
                                .map(|m| SegmentedOption::new(m.label()))
                                .collect(),
                            idx,
                        )
                        .label("Op")
                        .show_label(false)
                        .on_select(move |next_idx, _, cx| {
                            if let Some(&next_op) = LogicOp::ALL.get(next_idx) {
                                vo.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Logic { op: next_op, a, b },
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::bool(SocketKey::A.as_str(), a)
                            .label("A")
                            .on_change(move |next, _, cx| {
                                va.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Logic { op, a: next, b },
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::bool(SocketKey::B.as_str(), b)
                            .label("B")
                            .on_change(move |next, _, cx| {
                                vb.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Logic { op, a, b: next },
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::display("result", evaluated)
                            .label("Out")
                            .socket_type(SocketTypeUi::Bool),
                    );
            }
            NodeParams::NodeGroup => {
                let name = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::NAME));
                let value = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::VALUE));
                card = card
                    .child(NodeField::display("name", name).label("Name"))
                    .child(
                        NodeField::display("value", value)
                            .label("Value")
                            .socket_type(SocketTypeUi::Number),
                    );
            }
            _ => {}
        }
        card
    }
}
