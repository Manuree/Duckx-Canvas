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
            NodeParams::Color {
                r,
                g,
                b,
                a,
                is_gradient,
                gradient,
            } => {
                card = self.populate_color_card(card, ctx, *r, *g, *b, *a, *is_gradient, gradient);
            }
            NodeParams::ColorRamp(ramp) => {
                card = self.populate_color_ramp_card(card, ctx, ramp);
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
            NodeParams::ChromaKey {
                key_r,
                key_g,
                key_b,
                similarity,
                smoothness,
                spill,
                clip_black,
                clip_white,
                choke,
                feather,
                invert_matte,
            } => {
                let base = NodeParams::ChromaKey {
                    key_r: *key_r,
                    key_g: *key_g,
                    key_b: *key_b,
                    similarity: *similarity,
                    smoothness: *smoothness,
                    spill: *spill,
                    clip_black: *clip_black,
                    clip_white: *clip_white,
                    choke: *choke,
                    feather: *feather,
                    invert_matte: *invert_matte,
                };
                let color = Color::rgb8(
                    key_r.round().clamp(0.0, 255.0) as u8,
                    key_g.round().clamp(0.0, 255.0) as u8,
                    key_b.round().clamp(0.0, 255.0) as u8,
                );
                let eff_sim =
                    effective_scalar_input(doc, obj_id, SocketKey::SIMILARITY, *similarity);
                let eff_smo =
                    effective_scalar_input(doc, obj_id, SocketKey::SMOOTHNESS, *smoothness);
                let eff_spill = effective_scalar_input(doc, obj_id, SocketKey::SPILL, *spill);
                let eff_cb =
                    effective_scalar_input(doc, obj_id, SocketKey::CLIP_BLACK, *clip_black);
                let eff_cw =
                    effective_scalar_input(doc, obj_id, SocketKey::CLIP_WHITE, *clip_white);
                let eff_choke = effective_scalar_input(doc, obj_id, SocketKey::CHOKE, *choke);
                let eff_feather = effective_scalar_input(doc, obj_id, SocketKey::FEATHER, *feather);
                let eff_inv = doc
                    .effective_input(obj_id, SocketKey::INVERT_MATTE)
                    .and_then(|(from_object, from_socket)| {
                        doc.eval_lightweight_output(from_object, from_socket)
                    })
                    .and_then(|val| val.as_number())
                    .map(|v| v > 0.5)
                    .unwrap_or(*invert_matte);

                let mk_float = |key: SocketKey,
                                lbl: &'static str,
                                val: f32,
                                range: std::ops::RangeInclusive<f32>,
                                step: f32,
                                precision: usize,
                                unit: &'static str,
                                update: fn(&mut NodeParams, f32)| {
                    let view = view.clone();
                    let cur = base.clone();
                    NodeField::float(key.as_str(), val, range)
                        .label(lbl)
                        .unit(unit)
                        .step(step)
                        .precision(precision)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            let mut next_params = cur.clone();
                            update(&mut next_params, next);
                            view.update(cx, |this, cx| {
                                this.set_node_params(obj_id, next_params, true, cx);
                            });
                        })
                };

                let vc_add = view.clone();
                let vc_rem = view.clone();
                let vc_chg = view.clone();
                let base_for_color = base.clone();
                let base_for_inv = base.clone();
                let v_inv = view.clone();

                card = card
                    .child(
                        NodeField::color("key_color", color)
                            .label("Key Color")
                            .socket_key(None)
                            .tooltip("Target color to remove (includes built-in screen eyedropper)")
                            .custom_colors(self.themes.custom_palette_colors())
                            .on_add_color(move |next, _, cx| {
                                vc_add.update(cx, |this, cx| {
                                    if this.themes.add_palette_color(next) {
                                        cx.notify();
                                    }
                                });
                            })
                            .on_remove_color(move |next, _, cx| {
                                vc_rem.update(cx, |this, cx| {
                                    if this.themes.remove_palette_color(next) {
                                        cx.notify();
                                    }
                                });
                            })
                            .on_change(move |next, _, cx| {
                                let [nr, ng, nb] = next.to_rgb8();
                                let mut next_params = base_for_color.clone();
                                if let NodeParams::ChromaKey {
                                    key_r,
                                    key_g,
                                    key_b,
                                    ..
                                } = &mut next_params
                                {
                                    *key_r = nr as f32;
                                    *key_g = ng as f32;
                                    *key_b = nb as f32;
                                }
                                vc_chg.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next_params, true, cx);
                                });
                            }),
                    )
                    .child(mk_float(
                        SocketKey::SIMILARITY,
                        "Similarity",
                        eff_sim,
                        0.0..=100.0,
                        0.5,
                        1,
                        "%",
                        |p, v| {
                            if let NodeParams::ChromaKey { similarity, .. } = p {
                                *similarity = v;
                            }
                        },
                    ))
                    .child(mk_float(
                        SocketKey::SMOOTHNESS,
                        "Smoothness",
                        eff_smo,
                        0.0..=100.0,
                        0.5,
                        1,
                        "%",
                        |p, v| {
                            if let NodeParams::ChromaKey { smoothness, .. } = p {
                                *smoothness = v;
                            }
                        },
                    ))
                    .child(mk_float(
                        SocketKey::SPILL,
                        "Spill",
                        eff_spill,
                        0.0..=100.0,
                        1.0,
                        0,
                        "%",
                        |p, v| {
                            if let NodeParams::ChromaKey { spill, .. } = p {
                                *spill = v;
                            }
                        },
                    ))
                    .child(mk_float(
                        SocketKey::CLIP_BLACK,
                        "Clip Black",
                        eff_cb,
                        0.0..=100.0,
                        1.0,
                        0,
                        "%",
                        |p, v| {
                            if let NodeParams::ChromaKey { clip_black, .. } = p {
                                *clip_black = v;
                            }
                        },
                    ))
                    .child(mk_float(
                        SocketKey::CLIP_WHITE,
                        "Clip White",
                        eff_cw,
                        0.0..=100.0,
                        1.0,
                        0,
                        "%",
                        |p, v| {
                            if let NodeParams::ChromaKey { clip_white, .. } = p {
                                *clip_white = v;
                            }
                        },
                    ))
                    .child(mk_float(
                        SocketKey::CHOKE,
                        "Choke",
                        eff_choke,
                        -16.0..=16.0,
                        0.5,
                        1,
                        "px",
                        |p, v| {
                            if let NodeParams::ChromaKey { choke, .. } = p {
                                *choke = v;
                            }
                        },
                    ))
                    .child(mk_float(
                        SocketKey::FEATHER,
                        "Feather",
                        eff_feather,
                        0.0..=32.0,
                        0.5,
                        1,
                        "px",
                        |p, v| {
                            if let NodeParams::ChromaKey { feather, .. } = p {
                                *feather = v;
                            }
                        },
                    ))
                    .child(
                        NodeField::bool(SocketKey::INVERT_MATTE.as_str(), eff_inv)
                            .label("Invert")
                            .tooltip("Invert the matte to keep the keyed color")
                            .on_change(move |next, _, cx| {
                                let mut next_params = base_for_inv.clone();
                                if let NodeParams::ChromaKey { invert_matte, .. } = &mut next_params
                                {
                                    *invert_matte = next;
                                }
                                v_inv.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next_params, false, cx);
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
            NodeParams::ImageToAscii(opts) => {
                use duckx_core::{AsciiCharsetKind, AsciiDither};
                let base = opts.clone();
                let eff_w = effective_scalar_input(doc, obj_id, SocketKey::WIDTH, opts.width as f32)
                    .round()
                    .clamp(4.0, 200.0);
                let eff_b =
                    effective_scalar_input(doc, obj_id, SocketKey::BRIGHTNESS, opts.brightness)
                        .clamp(-1.0, 1.0);
                let eff_c =
                    effective_scalar_input(doc, obj_id, SocketKey::CONTRAST, opts.contrast)
                        .clamp(-1.0, 1.0);
                let eff_t =
                    effective_scalar_input(doc, obj_id, SocketKey::THRESHOLD, opts.threshold)
                        .clamp(0.0, 1.0);

                let vc = view.clone();
                let b_cs = base.clone();
                card = card.child(
                    NodeField::dropdown_options(
                        "charset",
                        enum_dropdown_options(
                            &AsciiCharsetKind::ALL,
                            |k| k.as_str(),
                            |k| k.label(),
                        ),
                        Some(SharedString::from(opts.charset.as_str())),
                    )
                    .label("Charset")
                    .on_select(move |val, _, cx| {
                        let mut next = b_cs.clone();
                        next.charset = AsciiCharsetKind::parse(val.as_ref());
                        vc.update(cx, |this, cx| {
                            this.set_node_params(obj_id, NodeParams::ImageToAscii(next), false, cx);
                        });
                    }),
                );

                if opts.charset == AsciiCharsetKind::Custom {
                    let vch = view.clone();
                    let b_ch = base.clone();
                    card = card.child(
                        NodeField::string("custom_chars", opts.custom_chars.clone())
                            .label("Ramp")
                            .placeholder(" .:-=+*#%@")
                            .on_change(move |val, _, cx| {
                                let mut next = b_ch.clone();
                                next.custom_chars = val;
                                vch.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ImageToAscii(next),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
                }

                let dither_idx = AsciiDither::ALL
                    .iter()
                    .position(|d| *d == opts.dither)
                    .unwrap_or(0);
                let vd = view.clone();
                let b_d = base.clone();
                card = card.child(
                    NodeField::segmented(
                        "dither",
                        vec![
                            SegmentedOption::new("None"),
                            SegmentedOption::new("Bayer"),
                            SegmentedOption::new("Floyd"),
                        ],
                        dither_idx,
                    )
                    .label("Dither")
                    .on_select(move |idx, _, cx| {
                        if let Some(&next_d) = AsciiDither::ALL.get(idx) {
                            let mut next = b_d.clone();
                            next.dither = next_d;
                            vd.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ImageToAscii(next),
                                    false,
                                    cx,
                                );
                            });
                        }
                    }),
                );

                let vw = view.clone();
                let b_w = base.clone();
                card = card.child(
                    NodeField::float(SocketKey::WIDTH.as_str(), eff_w, 4.0..=200.0)
                        .label("Cols")
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change(move |next_w, _, cx| {
                            let mut next = b_w.clone();
                            next.width = next_w.round().clamp(4.0, 200.0) as usize;
                            vw.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ImageToAscii(next),
                                    true,
                                    cx,
                                );
                            });
                        }),
                );

                let vb = view.clone();
                let b_b = base.clone();
                card = card.child(
                    NodeField::float(SocketKey::BRIGHTNESS.as_str(), eff_b, -1.0..=1.0)
                        .label("Bright")
                        .step(0.02)
                        .precision(2)
                        .slider(true)
                        .signed(true)
                        .on_change(move |val, _, cx| {
                            let mut next = b_b.clone();
                            next.brightness = val;
                            vb.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ImageToAscii(next),
                                    true,
                                    cx,
                                );
                            });
                        }),
                );

                let vct = view.clone();
                let b_ct = base.clone();
                card = card.child(
                    NodeField::float(SocketKey::CONTRAST.as_str(), eff_c, -1.0..=1.0)
                        .label("Contrast")
                        .step(0.02)
                        .precision(2)
                        .slider(true)
                        .signed(true)
                        .on_change(move |val, _, cx| {
                            let mut next = b_ct.clone();
                            next.contrast = val;
                            vct.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ImageToAscii(next),
                                    true,
                                    cx,
                                );
                            });
                        }),
                );

                if matches!(
                    opts.charset,
                    AsciiCharsetKind::Braille | AsciiCharsetKind::Edge
                ) || doc.is_driven(obj_id, SocketKey::THRESHOLD)
                {
                    let vt = view.clone();
                    let b_t = base.clone();
                    card = card.child(
                        NodeField::float(SocketKey::THRESHOLD.as_str(), eff_t, 0.0..=1.0)
                            .label("Threshold")
                            .step(0.02)
                            .precision(2)
                            .slider(true)
                            .on_change(move |val, _, cx| {
                                let mut next = b_t.clone();
                                next.threshold = val;
                                vt.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ImageToAscii(next),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
                }

                let vi = view.clone();
                let b_i = base.clone();
                let vr = view.clone();
                let b_r = base.clone();
                card = card
                    .child(
                        NodeField::bool("invert", opts.invert)
                            .label("Invert")
                            .on_change(move |val, _, cx| {
                                let mut next = b_i.clone();
                                next.invert = val;
                                vi.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ImageToAscii(next),
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::bool("resize_board", opts.resize_board)
                            .label("Resize Board")
                            .on_change(move |val, _, cx| {
                                let mut next = b_r.clone();
                                next.resize_board = val;
                                vr.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ImageToAscii(next),
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    );

                let has_image = doc.effective_input(obj_id, SocketKey::IMAGE).is_some();
                let target_count = doc.connected_ascii_targets(obj_id).len()
                    + doc.connected_text_targets(obj_id).len();
                let sink = self.nodes.sinks.get(&obj_id);
                let status = if !has_image {
                    "Connect RGBA input".to_string()
                } else if let Some(SinkEvalUiState::Error(msg)) = sink.map(|s| &s.eval_state) {
                    msg.clone()
                } else if let Some(out) = sink.and_then(|s| s.ascii_output.as_ref()) {
                    if target_count > 0 {
                        format!("{} × {} → {} target(s)", out.width, out.height, target_count)
                    } else {
                        format!("{} × {}", out.width, out.height)
                    }
                } else {
                    "Waiting…".to_string()
                };
                card = card.child(NodeField::display("status", status));

                if target_count == 0
                    && let Some(lines) = sink.and_then(|s| s.ascii_preview_lines.as_ref())
                    && !lines.is_empty()
                {
                    let ui_scale = (ctx.zoom * node.content_scale).max(0.05);
                    let scaled = ctx.theme.scaled(ui_scale);
                    let preview_text: String = lines.iter().take(12).cloned().collect::<Vec<_>>().join("\n");
                    let preview_el = div()
                        .w_full()
                        .overflow_hidden()
                        .rounded(px(scaled.frame.radius_min.max(2.0)))
                        .bg(gpui_duckx::to_hsla(scaled.field.bg))
                        .border_1()
                        .border_color(gpui_duckx::to_hsla(scaled.border))
                        .px(px(6.0 * ui_scale))
                        .py(px(4.0 * ui_scale))
                        .font_family(gpui_duckx::MONO_FONT_FAMILY)
                        .text_size(px((7.5 * ui_scale).max(1.0)))
                        .line_height(px((9.0 * ui_scale).max(1.0)))
                        .text_color(gpui_duckx::to_hsla(scaled.text.primary))
                        .whitespace_nowrap()
                        .child(preview_text);
                    card = card.child(NodeField::custom("ascii_preview", preview_el));
                }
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
                let out_w_driven = doc.effective_input(obj_id, SocketKey::OUT_W).is_some();
                let out_h_driven = doc.effective_input(obj_id, SocketKey::OUT_H).is_some();
                let source = doc.wired_image_pixel_size(obj_id, SocketKey::IMAGE);
                let aspect = if lock_ratio {
                    source.unwrap_or((width, height))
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
                    .tooltip("Pixels uses New W and New H. Scale and Long edge use the image size.")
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
                if let Some((source_w, source_h)) = source {
                    card = card.child(
                        NodeField::display("source", format!("{source_w} × {source_h}"))
                            .label("Source")
                            .mono(true),
                    );
                }
                match fit {
                    ResizeFit::Pixels => {
                        let shown_w = if out_w_driven {
                            effective_scalar_input(doc, obj_id, SocketKey::OUT_W, width as f32)
                                .round()
                                .clamp(1.0, 16_384.0) as i32
                        } else {
                            width as i32
                        };
                        let shown_h = if out_h_driven {
                            effective_scalar_input(doc, obj_id, SocketKey::OUT_H, height as f32)
                                .round()
                                .clamp(1.0, 16_384.0) as i32
                        } else {
                            height as i32
                        };
                        card = card.child(
                            NodeField::row("size")
                                .child(
                                    NodeField::int("out-w", shown_w, 1..=16384)
                                        .socket_key(Some(SharedString::from(
                                            SocketKey::OUT_W.as_str(),
                                        )))
                                        .label("W")
                                        .tooltip(
                                            "Output width in pixels. Connect New W to match another image.",
                                        )
                                        .on_change(move |next, _, cx| {
                                            let (next_w, next_h) = if out_h_driven {
                                                ((next.max(1) as u32).min(16_384), height)
                                            } else {
                                                NodeParams::apply_locked_resize(
                                                    aspect.0,
                                                    aspect.1,
                                                    lock_ratio,
                                                    true,
                                                    next.max(1) as u32,
                                                )
                                            };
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
                                    NodeField::int("out-h", shown_h, 1..=16384)
                                        .socket_key(Some(SharedString::from(
                                            SocketKey::OUT_H.as_str(),
                                        )))
                                        .label("H")
                                        .tooltip(
                                            "Output height in pixels. Connect New H to match another image.",
                                        )
                                        .on_change(move |next, _, cx| {
                                            let (next_w, next_h) = if out_w_driven {
                                                (width, (next.max(1) as u32).min(16_384))
                                            } else {
                                                NodeParams::apply_locked_resize(
                                                    aspect.0,
                                                    aspect.1,
                                                    lock_ratio,
                                                    false,
                                                    next.max(1) as u32,
                                                )
                                            };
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
                                .tooltip("Percent of the image size")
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
                if let Some((bw, bh)) = source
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
            NodeParams::BlendingEffect { layers } => {
                let ui_scale = (ctx.zoom * node.content_scale).max(0.05);
                let blend_items = blend_mode_dropdown_items();
                let layers = layers.clone();
                let layer_count = layers.len().clamp(1, MAX_BLEND_LAYERS);
                let at_limit = layer_count >= MAX_BLEND_LAYERS;
                let va = view.clone();
                let layers_for_add = layers.clone();
                card = card.child(
                    NodeField::button("layer-add", "Add Layer")
                        .icon("plus")
                        .disabled(at_limit)
                        .tooltip("Add blend layer on top")
                        .on_click(move |_, cx| {
                            let mut next_layers = layers_for_add.clone();
                            if next_layers.len() >= MAX_BLEND_LAYERS {
                                return;
                            }
                            next_layers.push(BlendLayer::new(next_blend_layer_name(&next_layers)));
                            va.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::BlendingEffect {
                                        layers: next_layers,
                                    },
                                    false,
                                    cx,
                                );
                            });
                        }),
                );

                let group_id = SharedString::from(format!("blend-layers-{}", node_key(obj_id)));
                for idx in (0..layer_count).rev() {
                    let layer = &layers[idx];
                    let display_name = resolved_blend_layer_name(&layer.name, idx);
                    let opacity_key = SocketKey::BLEND_LAYER_OPACITIES[idx];
                    let eff_op = effective_scalar_input(doc, obj_id, opacity_key, layer.opacity);

                    let vv = view.clone();
                    let vr = view.clone();
                    let vn = view.clone();
                    let vm = view.clone();
                    let vo = view.clone();
                    let vdrag = view.clone();

                    let layers_for_vis = layers.clone();
                    let layers_for_name = layers.clone();
                    let layers_for_mode = layers.clone();
                    let layers_for_op = layers.clone();
                    let cur_visible = layer.visible;
                    let cur_mode = layer.mode;

                    let row_top = NodeField::row(format!("layer-r1-{idx}"))
                        .child(
                            NodeField::dropdown(
                                format!("layer-mode-{idx}"),
                                blend_items.clone(),
                                Some(SharedString::from(cur_mode.as_str())),
                            )
                            .show_label(false)
                            .searchable(true)
                            .search_placeholder("Search blend mode…")
                            .menu_width(px(195.0 * ui_scale))
                            .max_menu_height(px(320.0))
                            .on_select(move |val, _, cx| {
                                if let Some(next_m) = BlendMode::parse(val.as_ref()) {
                                    let mut next_layers = layers_for_mode.clone();
                                    if let Some(slot) = next_layers.get_mut(idx) {
                                        slot.mode = next_m;
                                    }
                                    vm.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            NodeParams::BlendingEffect {
                                                layers: next_layers,
                                            },
                                            false,
                                            cx,
                                        );
                                    });
                                }
                            }),
                        )
                        .fixed_child(
                            NodeField::float(opacity_key.as_str(), eff_op, 0.0..=100.0)
                                .show_label(false)
                                .show_steppers(false)
                                .slider(false)
                                .compact_digits(3)
                                .step(1.0)
                                .precision(0)
                                .tooltip("Opacity")
                                .tooltip_description(
                                    "Opacity (0–100%). A connected image replaces this percent. White is fully on, black and transparent are off.",
                                )
                                .on_change(move |next, _, cx| {
                                    let mut next_layers = layers_for_op.clone();
                                    if let Some(slot) = next_layers.get_mut(idx) {
                                        slot.opacity = next;
                                    }
                                    vo.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            NodeParams::BlendingEffect {
                                                layers: next_layers,
                                            },
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .fixed_child(
                            NodeField::button(format!("layer-del-{idx}"), "Remove")
                                .icon("x")
                                .icon_only(true)
                                .ghost()
                                .fill_width(false)
                                .disabled(layer_count <= 1)
                                .tooltip("Remove layer")
                                .on_click(move |_, cx| {
                                    vr.update(cx, |this, cx| {
                                        this.remove_node_blend_layer(obj_id, idx, cx);
                                    });
                                }),
                        );

                    let row_bottom = NodeField::row(format!("layer-r2-{idx}"))
                        .fixed_child(
                            NodeField::button(format!("layer-vis-{idx}"), "Visibility")
                                .icon(if layer.visible { "eye" } else { "eye-off" })
                                .icon_only(true)
                                .ghost()
                                .fill_width(false)
                                .tooltip(if layer.visible {
                                    "Hide layer"
                                } else {
                                    "Show layer"
                                })
                                .on_click(move |_, cx| {
                                    let mut next_layers = layers_for_vis.clone();
                                    if let Some(slot) = next_layers.get_mut(idx) {
                                        slot.visible = !cur_visible;
                                    }
                                    vv.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            NodeParams::BlendingEffect {
                                                layers: next_layers,
                                            },
                                            false,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .child(
                            NodeField::string(format!("layer-name-{idx}"), layer.name.clone())
                                .show_label(false)
                                .placeholder(default_blend_layer_name(idx))
                                .max_len(MAX_BLEND_LAYER_NAME_LEN)
                                .double_click_to_edit(true)
                                .dimmed(!layer.visible)
                                .on_change(move |next_name, _, cx| {
                                    let mut next_layers = layers_for_name.clone();
                                    if let Some(slot) = next_layers.get_mut(idx) {
                                        slot.name = next_name;
                                    }
                                    vn.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            NodeParams::BlendingEffect {
                                                layers: next_layers,
                                            },
                                            false,
                                            cx,
                                        );
                                    });
                                }),
                        );

                    let mut section =
                        NodeField::section(format!("layer-{idx}"), display_name.clone())
                            .show_header(false)
                            .child(row_top)
                            .child(row_bottom);

                    if layer_count > 1 {
                        section = section.reorder(
                            group_id.clone(),
                            idx,
                            display_name,
                            move |from_idx, to_idx, _, cx| {
                                vdrag.update(cx, |this, cx| {
                                    this.reorder_node_blend_layer(obj_id, from_idx, to_idx, cx);
                                });
                            },
                        );
                    }

                    card = card.child(section);
                }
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
            NodeParams::VectorMath { .. } => {
                card = self.populate_vector_math_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::MapRange { .. } => {
                card = self.populate_map_range_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::Clamp { .. } => {
                card = self.populate_clamp_card(card, obj_id, &node.params, doc, view);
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
            NodeParams::Boolean { .. } => {
                card = self.populate_boolean_card(card, obj_id, &node.params, view);
            }
            NodeParams::Logic { .. } => {
                card = self.populate_logic_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::Compare { .. } => {
                card = self.populate_compare_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::IfElse { .. } => {
                card = self.populate_if_else_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::Text { .. } => {
                card = self.populate_text_node_card(card, obj_id, &node.params, view);
            }
            NodeParams::ToText { .. } => {
                card = self.populate_to_text_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::ParseText { .. } => {
                card = self.populate_parse_text_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::JoinText { .. } => {
                card = self.populate_join_text_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::TextTemplate { .. } => {
                card = self.populate_text_template_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::ReplaceText { .. } => {
                card = self.populate_replace_text_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::TextTransform { .. } => {
                card = self.populate_text_transform_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::SliceSplitText { .. } => {
                card = self.populate_slice_split_text_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::TextInfo { .. } => {
                card = self.populate_text_info_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::TextMatch { .. } => {
                card = self.populate_text_match_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::TextToImage(_) => {
                card = self.populate_text_to_image_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::ImageToText(_) => {
                card = self.populate_image_to_text_card(card, obj_id, &node.params, doc, view);
            }
            NodeParams::GroupInput | NodeParams::GroupOutput => {
                let ports = nearest_node_group_parent(doc, obj_id)
                    .and_then(|group| doc.object_payload(group))
                    .and_then(|payload| match payload {
                        Payload::Node(group_node) => match group_node.params {
                            NodeParams::NodeGroup(data) => Some(data.ports),
                            _ => None,
                        },
                        _ => None,
                    });
                let is_input = matches!(node.params, NodeParams::GroupInput);
                let want = if is_input {
                    SocketDir::In
                } else {
                    SocketDir::Out
                };
                let rows: Vec<_> = ports
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|port| port.dir == want)
                    .collect();
                if rows.is_empty() {
                    card =
                        card.child(NodeField::display("ports", "No sockets yet").show_label(false));
                } else {
                    for port in rows {
                        card = card.child(
                            NodeField::display(port.key.as_str(), "")
                                .label(port.display_label().to_string())
                                .show_label(true)
                                .socket_type(socket_type_to_ui(port.ty)),
                        );
                    }
                }
                let default_ty = if is_input {
                    SocketType::Number
                } else {
                    SocketType::Image
                };
                let add_view = view.clone();
                card = card.child(
                    NodeField::button(
                        "add-port",
                        if is_input { "Add Input" } else { "Add Output" },
                    )
                    .icon("plus")
                    .on_click(move |_, cx| {
                        add_view.update(cx, |this, cx| {
                            this.add_node_group_port(obj_id, want, default_ty, cx);
                        });
                    }),
                );
            }
            NodeParams::NodeGroup(data) => {
                if data.ports.is_empty() {
                    let cfg_view = view.clone();
                    card = card
                        .child(
                            NodeField::display("ports", "Pin a parameter or add custom sockets")
                                .show_label(false),
                        )
                        .child(
                            NodeField::button("configure-group", "Configure Interface")
                                .icon("adjustments")
                                .on_click(move |_, cx| {
                                    cfg_view.update(cx, |this, cx| {
                                        this.open_node_group_editor(obj_id, cx);
                                    });
                                }),
                        );
                } else {
                    for port in &data.ports {
                        let port_key = port.key;
                        let key_str = port.key.as_str().to_string();
                        let label = port.display_label().to_string();
                        let desc = port.description.clone();
                        if port.dir == SocketDir::Out {
                            let readout = doc
                                .eval_lightweight_output(obj_id, port_key)
                                .map(|val| val.format_compact())
                                .unwrap_or_else(|| port.ty.label().to_string());
                            card = card.child(
                                NodeField::display(format!("out-{key_str}"), readout)
                                    .label(label)
                                    .socket_type(socket_type_to_ui(port.ty)),
                            );
                            continue;
                        }

                        match port.ty {
                            SocketType::Number => {
                                let fallback = match port.default_value {
                                    GroupPortValue::Number(v) => v,
                                    _ => 0.0_f32.clamp(
                                        port.number.min,
                                        port.number.max.max(port.number.min),
                                    ),
                                };
                                let eff = effective_scalar_input(doc, obj_id, port_key, fallback);
                                let cfg = &port.number;
                                let lo = cfg.min.min(cfg.max);
                                let hi = cfg.max.max(lo + if cfg.integer { 1.0 } else { 0.001 });
                                let v_num = view.clone();
                                if cfg.integer {
                                    let i_lo = lo.round() as i32;
                                    let i_hi = (hi.round() as i32).max(i_lo + 1);
                                    let mut field =
                                        NodeField::int(key_str, eff.round() as i32, i_lo..=i_hi)
                                            .label(label)
                                            .step((cfg.step.round() as i32).max(1))
                                            .show_slider(cfg.slider)
                                            .on_change(move |next, _, cx| {
                                                v_num.update(cx, |this, cx| {
                                                    this.mutate_node_group(
                                                        obj_id,
                                                        true,
                                                        |data| {
                                                            if let Some(p) = data.port_mut(port_key)
                                                            {
                                                                p.default_value =
                                                                    GroupPortValue::Number(
                                                                        next as f32,
                                                                    );
                                                            }
                                                        },
                                                        cx,
                                                    );
                                                });
                                            });
                                    if !cfg.unit.is_empty() {
                                        field = field.unit(cfg.unit.clone());
                                    }
                                    if !desc.is_empty() {
                                        field = field.tooltip(desc);
                                    }
                                    card = card.child(field);
                                } else {
                                    let mut field = NodeField::float(key_str, eff, lo..=hi)
                                        .label(label)
                                        .step(cfg.step)
                                        .precision(cfg.precision as usize)
                                        .slider(cfg.slider)
                                        .on_change(move |next, _, cx| {
                                            v_num.update(cx, |this, cx| {
                                                this.mutate_node_group(
                                                    obj_id,
                                                    true,
                                                    |data| {
                                                        if let Some(p) = data.port_mut(port_key) {
                                                            let lo = p.number.min;
                                                            let hi = p.number.max.max(lo);
                                                            p.default_value =
                                                                GroupPortValue::Number(
                                                                    next.clamp(lo, hi),
                                                                );
                                                        }
                                                    },
                                                    cx,
                                                );
                                            });
                                        });
                                    if !cfg.unit.is_empty() {
                                        field = field.unit(cfg.unit.clone());
                                    }
                                    if !desc.is_empty() {
                                        field = field.tooltip(desc);
                                    }
                                    card = card.child(field);
                                }
                            }
                            SocketType::Bool => {
                                let fallback =
                                    matches!(port.default_value, GroupPortValue::Bool(true));
                                let eff = effective_scalar_input(
                                    doc,
                                    obj_id,
                                    port_key,
                                    if fallback { 1.0 } else { 0.0 },
                                ) > 0.5;
                                let v_bool = view.clone();
                                let mut field = NodeField::bool(key_str, eff)
                                    .label(label)
                                    .on_change(move |next, _, cx| {
                                        v_bool.update(cx, |this, cx| {
                                            this.mutate_node_group(
                                                obj_id,
                                                false,
                                                |data| {
                                                    if let Some(p) = data.port_mut(port_key) {
                                                        p.default_value =
                                                            GroupPortValue::Bool(next);
                                                    }
                                                },
                                                cx,
                                            );
                                        });
                                    });
                                if !desc.is_empty() {
                                    field = field.tooltip(desc);
                                }
                                card = card.child(field);
                            }
                            SocketType::Text => {
                                let stored = match &port.default_value {
                                    GroupPortValue::Text(s) => s.clone(),
                                    _ => String::new(),
                                };
                                let eff = doc
                                    .effective_input(obj_id, port_key)
                                    .and_then(|(src, sock)| doc.eval_lightweight_output(src, sock))
                                    .map(|val| val.format_compact())
                                    .unwrap_or(stored);
                                let v_str = view.clone();
                                let mut field = NodeField::string(key_str, eff)
                                    .label(label)
                                    .on_change(move |next, _, cx| {
                                        v_str.update(cx, |this, cx| {
                                            this.mutate_node_group(
                                                obj_id,
                                                true,
                                                |data| {
                                                    if let Some(p) = data.port_mut(port_key) {
                                                        p.default_value =
                                                            GroupPortValue::Text(next);
                                                    }
                                                },
                                                cx,
                                            );
                                        });
                                    });
                                if !desc.is_empty() {
                                    field = field.tooltip(desc);
                                }
                                card = card.child(field);
                            }
                            SocketType::Color => {
                                let stored = port
                                    .default_rgba()
                                    .unwrap_or(duckx_core::Rgba::new(1.0, 1.0, 1.0, 1.0));
                                let eff = doc
                                    .effective_input(obj_id, port_key)
                                    .and_then(|(src, sock)| doc.eval_color_output(src, sock))
                                    .unwrap_or(stored);
                                let v_col = view.clone();
                                let mut field = NodeField::color(key_str, ui_color(eff))
                                    .label(label)
                                    .custom_colors(self.themes.custom_palette_colors())
                                    .on_change(move |next, _, cx| {
                                        v_col.update(cx, |this, cx| {
                                            this.mutate_node_group(
                                                obj_id,
                                                true,
                                                |data| {
                                                    if let Some(p) = data.port_mut(port_key) {
                                                        let c = core_rgba(next);
                                                        p.default_value = GroupPortValue::Color([
                                                            c.r, c.g, c.b, c.a,
                                                        ]);
                                                    }
                                                },
                                                cx,
                                            );
                                        });
                                    });
                                if !desc.is_empty() {
                                    field = field.tooltip(desc);
                                }
                                card = card.child(field);
                            }
                            SocketType::Vec2 => {
                                let stored = match port.default_value {
                                    GroupPortValue::Vec2(v) => v,
                                    _ => [0.0, 0.0],
                                };
                                let v_vec = view.clone();
                                let mut field =
                                    NodeField::vec2(key_str, stored, -100_000.0..=100_000.0)
                                        .label(label)
                                        .step(1.0)
                                        .precision(2)
                                        .on_change_vec2(move |next, _, cx| {
                                            v_vec.update(cx, |this, cx| {
                                                this.mutate_node_group(
                                                    obj_id,
                                                    true,
                                                    |data| {
                                                        if let Some(p) = data.port_mut(port_key) {
                                                            p.default_value =
                                                                GroupPortValue::Vec2(next);
                                                        }
                                                    },
                                                    cx,
                                                );
                                            });
                                        });
                                if !desc.is_empty() {
                                    field = field.tooltip(desc);
                                }
                                card = card.child(field);
                            }
                            SocketType::Image
                            | SocketType::Path
                            | SocketType::Object
                            | SocketType::Style
                            | SocketType::Handle
                            | SocketType::Any => {
                                card = card.child(
                                    NodeField::display(key_str, port.ty.label())
                                        .label(label)
                                        .socket_type(socket_type_to_ui(port.ty)),
                                );
                            }
                        }
                    }
                }
            }
            NodeParams::FillStroke { fill_on, .. } => {
                let fill_on = *fill_on;
                let paint = duckx_render::fill_stroke_paint(doc, obj_id, &node.params);
                let fill = Color {
                    r: paint.fill.r,
                    g: paint.fill.g,
                    b: paint.fill.b,
                    a: paint.fill.a,
                };
                let stroke = Color {
                    r: paint.stroke.r,
                    g: paint.stroke.g,
                    b: paint.stroke.b,
                    a: paint.stroke.a,
                };
                let status = self
                    .nodes
                    .fill_stroke_status
                    .get(&obj_id)
                    .cloned()
                    .unwrap_or_else(|| "Connect a Path".to_string());
                let current = node.params.clone();
                let v_fill = view.clone();
                let v_on = view.clone();
                let v_stroke = view.clone();
                let v_width = view.clone();
                let v_add = view.clone();
                let v_rem = view.clone();
                let palette = self.themes.custom_palette_colors();
                card = card
                    .child(NodeField::display("status", status).label("Status"))
                    .child(
                        NodeField::color("fill", fill)
                            .label("Fill")
                            .tooltip("Fill color")
                            .tooltip_description(
                                "A wired color replaces this swatch and turns the fill on",
                            )
                            .custom_colors(palette.clone())
                            .on_add_color({
                                let v_add = v_add.clone();
                                move |next, _, cx| {
                                    v_add.update(cx, |this, cx| {
                                        if this.themes.add_palette_color(next) {
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .on_remove_color({
                                let v_rem = v_rem.clone();
                                move |next, _, cx| {
                                    v_rem.update(cx, |this, cx| {
                                        if this.themes.remove_palette_color(next) {
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .on_change({
                                let current = current.clone();
                                move |next, _, cx| {
                                    let mut next_params = current.clone();
                                    if let NodeParams::FillStroke {
                                        fill_r,
                                        fill_g,
                                        fill_b,
                                        fill_a,
                                        ..
                                    } = &mut next_params
                                    {
                                        *fill_r = next.r;
                                        *fill_g = next.g;
                                        *fill_b = next.b;
                                        *fill_a = next.a;
                                    }
                                    v_fill.update(cx, |this, cx| {
                                        this.set_node_params(obj_id, next_params, true, cx);
                                    });
                                }
                            }),
                    )
                    .child(
                        NodeField::bool("fill-on", fill_on)
                            .socket_key(None)
                            .label("Fill")
                            .tooltip("Turn the fill on or off")
                            .on_change({
                                let current = current.clone();
                                move |next, _, cx| {
                                    let mut next_params = current.clone();
                                    if let NodeParams::FillStroke { fill_on, .. } = &mut next_params
                                    {
                                        *fill_on = next;
                                    }
                                    v_on.update(cx, |this, cx| {
                                        this.set_node_params(obj_id, next_params, false, cx);
                                    });
                                }
                            }),
                    )
                    .child(
                        NodeField::color("stroke", stroke)
                            .label("Stroke")
                            .tooltip("Stroke color")
                            .custom_colors(palette)
                            .on_add_color(move |next, _, cx| {
                                v_add.update(cx, |this, cx| {
                                    if this.themes.add_palette_color(next) {
                                        cx.notify();
                                    }
                                });
                            })
                            .on_remove_color(move |next, _, cx| {
                                v_rem.update(cx, |this, cx| {
                                    if this.themes.remove_palette_color(next) {
                                        cx.notify();
                                    }
                                });
                            })
                            .on_change({
                                let current = current.clone();
                                move |next, _, cx| {
                                    let mut next_params = current.clone();
                                    if let NodeParams::FillStroke {
                                        stroke_r,
                                        stroke_g,
                                        stroke_b,
                                        stroke_a,
                                        ..
                                    } = &mut next_params
                                    {
                                        *stroke_r = next.r;
                                        *stroke_g = next.g;
                                        *stroke_b = next.b;
                                        *stroke_a = next.a;
                                    }
                                    v_stroke.update(cx, |this, cx| {
                                        this.set_node_params(obj_id, next_params, true, cx);
                                    });
                                }
                            }),
                    )
                    .child(
                        NodeField::float("width", paint.stroke_width, 0.0..=255.0)
                            .label("Width")
                            .step(0.5)
                            .precision(1)
                            .tooltip("Stroke width")
                            .on_change({
                                let current = current;
                                move |next, _, cx| {
                                    let mut next_params = current.clone();
                                    if let NodeParams::FillStroke { stroke_width, .. } =
                                        &mut next_params
                                    {
                                        *stroke_width = next;
                                    }
                                    v_width.update(cx, |this, cx| {
                                        this.set_node_params(obj_id, next_params, true, cx);
                                    });
                                }
                            }),
                    );
            }
            NodeParams::CreateOutline { split_by_color } => {
                let split = *split_by_color;
                let status = self
                    .nodes
                    .outline_status
                    .get(&obj_id)
                    .cloned()
                    .unwrap_or_else(|| "Connect a Text source".to_string());
                let v_split = view.clone();
                let v_place = view.clone();
                let v_place_svg = view.clone();
                card = card
                    .child(NodeField::display("status", status).label("Status"))
                    .child(
                        NodeField::bool("split-by-color", split)
                            .label("Split by color")
                            .on_change(move |next, _, cx| {
                                v_split.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::CreateOutline {
                                            split_by_color: next,
                                        },
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::row("place-actions")
                            .child(
                                NodeField::button("place-outlines", "Place Outlines")
                                    .icon("vector-bezier")
                                    .tooltip("Place generated outline paths onto the canvas")
                                    .on_click(move |_, cx| {
                                        v_place.update(cx, |this, cx| {
                                            this.place_outline_from_node(obj_id, cx);
                                        });
                                    }),
                            )
                            .child(
                                NodeField::button("place-svg-object", "Place SVG Object")
                                    .icon("vector")
                                    .tooltip("Place generated SVG object onto the canvas · Shift+Click connects socket")
                                    .on_click(move |window, cx| {
                                        let connect = window.modifiers().shift;
                                        v_place_svg.update(cx, |this, cx| {
                                            this.place_svg_from_node(obj_id, connect, cx);
                                        });
                                    }),
                            ),
                    );
            }
            NodeParams::DepthOfField {
                bokeh,
                blades,
                bokeh_rotation,
                bokeh_roundness,
                focus,
                range,
                size,
                max_size,
                lens,
            } => {
                let (
                    bokeh,
                    blades,
                    bokeh_rotation,
                    bokeh_roundness,
                    focus,
                    range,
                    size,
                    max_size,
                    lens,
                ) = (
                    *bokeh,
                    *blades,
                    *bokeh_rotation,
                    *bokeh_roundness,
                    *focus,
                    *range,
                    *size,
                    *max_size,
                    *lens,
                );
                let eff_focus = effective_scalar_input(doc, obj_id, SocketKey::FOCUS, focus);
                let eff_size = effective_scalar_input(doc, obj_id, SocketKey::SIZE, size);
                let v_focus = view.clone();
                let v_range = view.clone();
                let v_size = view.clone();
                let v_max = view.clone();
                card = card
                    .child(
                        NodeField::float(SocketKey::FOCUS.as_str(), eff_focus, 0.0..=1.0)
                            .label("Focus")
                            .step(0.01)
                            .precision(2)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                v_focus.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        depth_of_field_params(
                                            bokeh,
                                            blades,
                                            bokeh_rotation,
                                            bokeh_roundness,
                                            next,
                                            range,
                                            size,
                                            max_size,
                                            lens,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float("range", range, 0.0..=1.0)
                            .label("Range")
                            .step(0.01)
                            .precision(2)
                            .slider(true)
                            .tooltip("Sharp band around Focus")
                            .tooltip_description(
                                "Needs a depth map. Total depth width kept sharp around Focus.",
                            )
                            .on_change(move |next, _, cx| {
                                v_range.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        depth_of_field_params(
                                            bokeh,
                                            blades,
                                            bokeh_rotation,
                                            bokeh_roundness,
                                            focus,
                                            next,
                                            size,
                                            max_size,
                                            lens,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::SIZE.as_str(), eff_size, 0.0..=128.0)
                            .label("Size")
                            .step(0.5)
                            .precision(1)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                v_size.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        depth_of_field_params(
                                            bokeh,
                                            blades,
                                            bokeh_rotation,
                                            bokeh_roundness,
                                            focus,
                                            range,
                                            next,
                                            max_size,
                                            lens,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float("max", max_size.unwrap_or(eff_size), 0.0..=128.0)
                            .label("Max")
                            .step(0.5)
                            .precision(1)
                            .slider(true)
                            .tooltip("Blur radius limit")
                            .tooltip_description("Follows Size until you set it")
                            .on_change(move |next, _, cx| {
                                v_max.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        depth_of_field_params(
                                            bokeh,
                                            blades,
                                            bokeh_rotation,
                                            bokeh_roundness,
                                            focus,
                                            range,
                                            size,
                                            Some(next),
                                            lens,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
                let bokeh_idx = BokehShape::ALL
                    .iter()
                    .position(|shape| *shape == bokeh)
                    .unwrap_or(0);
                let fringe_idx = AxialFringe::ALL
                    .iter()
                    .position(|colors| *colors == lens.axial_colors)
                    .unwrap_or(0);
                let v_bokeh = view.clone();
                let v_blades = view.clone();
                let v_rotation = view.clone();
                let v_roundness = view.clone();
                let v_axial = view.clone();
                let v_fringe = view.clone();
                card = card.child(
                    NodeField::segmented(
                        "bokeh",
                        BokehShape::ALL
                            .iter()
                            .map(|shape| SegmentedOption::new(shape.label()))
                            .collect(),
                        bokeh_idx,
                    )
                    .label("Bokeh")
                    .on_select(move |next_idx, _, cx| {
                        if let Some(&next_bokeh) = BokehShape::ALL.get(next_idx) {
                            v_bokeh.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    depth_of_field_params(
                                        next_bokeh,
                                        blades,
                                        bokeh_rotation,
                                        bokeh_roundness,
                                        focus,
                                        range,
                                        size,
                                        max_size,
                                        lens,
                                    ),
                                    false,
                                    cx,
                                );
                            });
                        }
                    }),
                );
                if bokeh == BokehShape::Blades {
                    card = card
                        .child(
                            NodeField::int("blades", i32::from(blades), 3..=8)
                                .label("Blades")
                                .on_change(move |next, _, cx| {
                                    v_blades.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            depth_of_field_params(
                                                bokeh,
                                                next.clamp(3, 8) as u8,
                                                bokeh_rotation,
                                                bokeh_roundness,
                                                focus,
                                                range,
                                                size,
                                                max_size,
                                                lens,
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .child(
                            NodeField::float("bokeh-rotation", bokeh_rotation, 0.0..=360.0)
                                .label("Rotation")
                                .step(1.0)
                                .precision(1)
                                .slider(true)
                                .on_change(move |next, _, cx| {
                                    v_rotation.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            depth_of_field_params(
                                                bokeh,
                                                blades,
                                                next,
                                                bokeh_roundness,
                                                focus,
                                                range,
                                                size,
                                                max_size,
                                                lens,
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .child(
                            NodeField::float("bokeh-roundness", bokeh_roundness, 0.0..=1.0)
                                .label("Roundness")
                                .step(0.01)
                                .precision(2)
                                .slider(true)
                                .on_change(move |next, _, cx| {
                                    v_roundness.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            depth_of_field_params(
                                                bokeh,
                                                blades,
                                                bokeh_rotation,
                                                next,
                                                focus,
                                                range,
                                                size,
                                                max_size,
                                                lens,
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                        );
                }
                card = card
                    .child(
                        NodeField::float("axial", lens.axial, 0.0..=1.0)
                            .label("Axial")
                            .step(0.01)
                            .precision(2)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                v_axial.update(cx, |this, cx| {
                                    let mut next_lens = lens;
                                    next_lens.axial = next;
                                    this.set_node_params(
                                        obj_id,
                                        depth_of_field_params(
                                            bokeh,
                                            blades,
                                            bokeh_rotation,
                                            bokeh_roundness,
                                            focus,
                                            range,
                                            size,
                                            max_size,
                                            next_lens,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::segmented(
                            "axial-colors",
                            AxialFringe::ALL
                                .iter()
                                .map(|colors| SegmentedOption::new(colors.label()))
                                .collect(),
                            fringe_idx,
                        )
                        .label("Fringe")
                        .on_select(move |next_idx, _, cx| {
                            if let Some(&next_colors) = AxialFringe::ALL.get(next_idx) {
                                v_fringe.update(cx, |this, cx| {
                                    let mut next_lens = lens;
                                    next_lens.axial_colors = next_colors;
                                    this.set_node_params(
                                        obj_id,
                                        depth_of_field_params(
                                            bokeh,
                                            blades,
                                            bokeh_rotation,
                                            bokeh_roundness,
                                            focus,
                                            range,
                                            size,
                                            max_size,
                                            next_lens,
                                        ),
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    );
            }
            NodeParams::Rasterize { scale } => {
                let scale = *scale;
                let view = view.clone();
                card = card.child(
                    NodeField::float("scale", scale, RASTER_SCALE_MIN..=RASTER_SCALE_MAX)
                        .label("Scale")
                        .unit("×")
                        .step(0.25)
                        .precision(2)
                        .tooltip("Scale")
                        .tooltip_description(
                            "Pixels per canvas unit. The long edge still stops at 4096.",
                        )
                        .on_change(move |next, _, cx| {
                            view.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::Rasterize { scale: next },
                                    true,
                                    cx,
                                );
                            });
                        }),
                );
            }
            NodeParams::Prompt { text, attachments } => {
                card = self.populate_prompt_card(card, ctx, text, attachments);
            }
            NodeParams::Ai(ai) => {
                card = self.populate_ai_card(card, obj_id, ai, doc, view);
            }
            NodeParams::Custom(custom) => {
                card = populate_custom_node_params(card, obj_id, custom, view, self);
            }
            NodeParams::Noise(params) => {
                card = populate_noise_card(card, obj_id, *params, doc, view, self);
            }
            NodeParams::Tile { .. } => {
                card = self.populate_tile_card(card, obj_id, &node.params, doc, view);
            }
            _ => {}
        }
        card
    }
}

#[allow(clippy::too_many_arguments)]
fn depth_of_field_params(
    bokeh: BokehShape,
    blades: u8,
    bokeh_rotation: f32,
    bokeh_roundness: f32,
    focus: f32,
    range: f32,
    size: f32,
    max_size: Option<f32>,
    lens: LensEffects,
) -> NodeParams {
    NodeParams::DepthOfField {
        bokeh,
        blades,
        bokeh_rotation,
        bokeh_roundness,
        focus,
        range,
        size,
        max_size,
        lens,
    }
}

fn with_custom_param(custom: &CustomNodeData, key: &str, value: serde_json::Value) -> NodeParams {
    let mut next = custom.clone();
    if !next.params.is_object() {
        next.params = serde_json::Value::Object(serde_json::Map::new());
    }
    if let Some(map) = next.params.as_object_mut() {
        map.insert(key.to_string(), value);
    }
    NodeParams::Custom(next)
}

fn custom_param_value<'a>(
    custom: &'a CustomNodeData,
    def: &'a duckx_core::CustomNodeParamDef,
) -> &'a serde_json::Value {
    custom.params.get(&def.key).unwrap_or(&def.default)
}

fn custom_color_from_json(val: &serde_json::Value) -> Color {
    if let Some(arr) = val.as_array() {
        let ch = |idx: usize, fallback: u8| {
            arr.get(idx)
                .and_then(|v| v.as_u64())
                .map(|n| n.min(255) as u8)
                .unwrap_or(fallback)
        };
        if arr.len() >= 3 {
            return Color::rgb8(ch(0, 255), ch(1, 255), ch(2, 255));
        }
    }
    Color::rgb8(255, 255, 255)
}

fn format_model_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn populate_custom_node_params(
    mut card: NodeCard,
    obj_id: ObjectId,
    custom: &CustomNodeData,
    view: &gpui::Entity<Editor>,
    editor: &Editor,
) -> NodeCard {
    if let Some(fault) = editor.addon_node_fault(obj_id, custom) {
        if fault.is_disconnected() {
            card = card
                .child(NodeField::display("addon-name", fault.addon_name.clone()).label("Add-on"))
                .child(NodeField::display("addon-type-id", custom.type_id.clone()).label("Node"))
                .child(NodeField::status(
                    "addon-fault-status",
                    NodeStatusKind::Error,
                    fault.message(),
                ));
            let v = view.clone();
            match fault.kind {
                crate::editor::ai_providers::AddonFaultKind::Disabled { plugin_id } => {
                    card = card.child(
                        NodeField::button("addon-fault-action", "Enable Add-on")
                            .icon("player-play")
                            .on_click(move |_, cx| {
                                let pid = plugin_id.clone();
                                v.update(cx, |this, cx| {
                                    this.ai.plugin_config.set_enabled(&pid, true);
                                    let _ = this.ai.plugin_config.save();
                                    this.nodes.node_errors.clear();
                                    this.refresh_models_plugins_snapshot();
                                    this.nodes.engine.invalidate_cache();
                                    this.show_toast(
                                        gpui_duckx::SnackbarKind::Info,
                                        format!("Enabled add-on `{pid}`."),
                                        cx,
                                    );
                                    if this.ai.plugin_schemas_stale()
                                        || this.ai.python_worker.is_running()
                                    {
                                        this.spawn_plugin_schema_sync(None, cx);
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                crate::editor::ai_providers::AddonFaultKind::LoadError(_) => {
                    card = card.child(
                        NodeField::button("addon-fault-action", "Reload Add-ons")
                            .icon("refresh")
                            .on_click(move |_, cx| {
                                v.update(cx, |this, cx| {
                                    this.nodes.node_errors.clear();
                                    this.refresh_models_plugins_snapshot();
                                    this.nodes.engine.invalidate_cache();
                                    this.spawn_plugin_schema_sync(
                                        Some("Reloaded add-ons".to_string()),
                                        cx,
                                    );
                                    cx.notify();
                                });
                            }),
                    );
                }
                crate::editor::ai_providers::AddonFaultKind::Missing => {
                    card = card.child(
                        NodeField::button("addon-fault-action", "Open Add-ons")
                            .icon("puzzle")
                            .on_click(move |_, cx| {
                                v.update(cx, |this, cx| {
                                    this.themes.settings_tab = gpui_duckx::SettingsTab::Addons;
                                    this.chrome.settings_open = true;
                                    this.refresh_models_plugins_snapshot();
                                    this.maybe_check_builtin_addons(cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
                crate::editor::ai_providers::AddonFaultKind::RuntimeError(_) => {}
            }
            return card;
        }
        card = card
            .child(NodeField::display("addon-name", fault.addon_name.clone()).label("Add-on"))
            .child(NodeField::status(
                "addon-runtime-error",
                NodeStatusKind::Error,
                fault.message(),
            ));
    }
    if custom.param_defs.is_empty() {
        return card.child(NodeField::display("type-id", custom.type_id.clone()).label("Type"));
    }
    let mut has_model_file = false;
    for def in &custom.param_defs {
        let key = def.key.clone();
        let label = if def.label.trim().is_empty() {
            def.key.clone()
        } else {
            def.label.clone()
        };
        let current = custom_param_value(custom, def);
        let base = custom.clone();
        let v = view.clone();
        match &def.kind {
            CustomParamKind::Float { min, max, step } => {
                let val = current.as_f64().unwrap_or(f64::from(*min)) as f32;
                let lo = (*min).min(*max);
                let hi = (*max).max(lo + f32::EPSILON);
                let step = if *step > 0.0 { *step } else { 0.1 };
                card = card.child(
                    NodeField::float(key.clone(), val.clamp(lo, hi), lo..=hi)
                        .label(label)
                        .step(step)
                        .on_change(move |next, _, cx| {
                            let updated = with_custom_param(&base, &key, serde_json::json!(next));
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, updated, true, cx);
                            });
                        }),
                );
            }
            CustomParamKind::Int { min, max } => {
                let lo = (*min).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                let hi = (*max)
                    .clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                    .max(i64::from(lo)) as i32;
                let val = (current.as_i64().unwrap_or(i64::from(lo)) as i32).clamp(lo, hi);
                card = card.child(
                    NodeField::int(key.clone(), val, lo..=hi)
                        .label(label)
                        .on_change(move |next, _, cx| {
                            let updated = with_custom_param(&base, &key, serde_json::json!(next));
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, updated, true, cx);
                            });
                        }),
                );
            }
            CustomParamKind::Bool => {
                let val = current.as_bool().unwrap_or(false);
                card = card.child(NodeField::bool(key.clone(), val).label(label).on_change(
                    move |next, _, cx| {
                        let updated = with_custom_param(&base, &key, serde_json::json!(next));
                        v.update(cx, |this, cx| {
                            this.set_node_params(obj_id, updated, false, cx);
                        });
                    },
                ));
            }
            CustomParamKind::String => {
                let val = current.as_str().unwrap_or("").to_string();
                card = card.child(NodeField::string(key.clone(), val).label(label).on_change(
                    move |next, _, cx| {
                        let updated = with_custom_param(&base, &key, serde_json::json!(next));
                        v.update(cx, |this, cx| {
                            this.set_node_params(obj_id, updated, false, cx);
                        });
                    },
                ));
            }
            CustomParamKind::Enum { options } => {
                let selected = current
                    .as_str()
                    .map(ToString::to_string)
                    .or_else(|| options.first().cloned())
                    .map(SharedString::from);
                let opts: Vec<DropdownOption> = options
                    .iter()
                    .map(|opt| DropdownOption::new(opt.clone(), opt.clone()))
                    .collect();
                card = card.child(
                    NodeField::dropdown_options(key.clone(), opts, selected)
                        .label(label)
                        .on_select(move |next, _, cx| {
                            let updated =
                                with_custom_param(&base, &key, serde_json::json!(next.as_ref()));
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, updated, false, cx);
                            });
                        }),
                );
            }
            CustomParamKind::Color => {
                let color = custom_color_from_json(current);
                card = card.child(NodeField::color(key.clone(), color).label(label).on_change(
                    move |next, _, cx| {
                        let [r, g, b] = next.to_rgb8();
                        let updated = with_custom_param(&base, &key, serde_json::json!([r, g, b]));
                        v.update(cx, |this, cx| {
                            this.set_node_params(obj_id, updated, false, cx);
                        });
                    },
                ));
            }
            CustomParamKind::ModelFile {
                category,
                extensions,
                ..
            } => {
                has_model_file = true;
                let cat = duckx_services::models::ModelCategory::parse(category)
                    .unwrap_or(duckx_services::models::ModelCategory::Custom);
                let allowed_exts: Vec<String> = extensions
                    .iter()
                    .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                    .filter(|e| !e.is_empty())
                    .collect();
                let discovered: Vec<_> = editor
                    .ai
                    .model_registry
                    .by_category(cat)
                    .into_iter()
                    .filter(|entry| {
                        allowed_exts.is_empty() || allowed_exts.contains(&entry.extension)
                    })
                    .collect();

                let current_path = current.as_str().unwrap_or("").trim().to_string();
                let is_missing = !current_path.is_empty()
                    && !discovered.iter().any(|entry| {
                        entry.relative_path.eq_ignore_ascii_case(&current_path)
                            || entry.id.eq_ignore_ascii_case(&current_path)
                    });

                let mut opts: Vec<DropdownOption> = Vec::with_capacity(discovered.len() + 1);
                if is_missing {
                    opts.push(
                        DropdownOption::new(current_path.clone(), current_path.clone())
                            .description("Missing file"),
                    );
                }
                for entry in &discovered {
                    opts.push(
                        DropdownOption::new(entry.relative_path.clone(), entry.name.clone())
                            .description(format!(
                                "{} · .{}",
                                format_model_size(entry.size_bytes),
                                entry.extension
                            )),
                    );
                }

                let selected = if !current_path.is_empty() {
                    Some(SharedString::from(current_path.clone()))
                } else {
                    None
                };

                let status_key = format!("{key}-status");
                card = card.child(
                    NodeField::dropdown_options(key.clone(), opts, selected)
                        .label(label)
                        .searchable(discovered.len() >= 6)
                        .on_select(move |next, _, cx| {
                            let updated =
                                with_custom_param(&base, &key, serde_json::json!(next.as_ref()));
                            v.update(cx, |this, cx| {
                                this.set_node_params(obj_id, updated, false, cx);
                            });
                        }),
                );

                if is_missing {
                    card = card.child(NodeField::status(
                        status_key,
                        NodeStatusKind::Warning,
                        format!("Model file not found in models/{}/", cat.dir_name()),
                    ));
                } else if discovered.is_empty() {
                    card = card.child(NodeField::status(
                        status_key,
                        NodeStatusKind::Info,
                        format!("No models in models/{}/", cat.dir_name()),
                    ));
                }
            }
        }
    }
    if has_model_file {
        let v = view.clone();
        card = card.child(
            NodeField::button("refresh-models", "Refresh Models")
                .icon("refresh")
                .on_click(move |_, cx| {
                    v.update(cx, |this, cx| {
                        this.ai.refresh_model_registry();
                        cx.notify();
                    });
                }),
        );
    }
    card
}

fn populate_noise_card(
    mut card: NodeCard,
    obj_id: ObjectId,
    params: NoiseParams,
    doc: &duckx_core::Document,
    view: &gpui::Entity<Editor>,
    editor: &Editor,
) -> NodeCard {
    let image_wired = doc.connection_to_input(obj_id, SocketKey::IMAGE).is_some();
    let seed_driven = doc.connection_to_input(obj_id, SocketKey::SEED).is_some();
    let warp_driven = doc
        .connection_to_input(obj_id, SocketKey::WARP_STRENGTH)
        .is_some();
    let show_worley = matches!(params.kind, NoiseKind::Worley | NoiseKind::Grunge);
    let show_octaves = params.fractal != NoiseFractal::Single;
    let show_warp_scale = !image_wired && (params.warp_strength != 0.0 || warp_driven);
    let dim_idx = NoiseDimension::ALL
        .iter()
        .position(|d| *d == params.dimension)
        .unwrap_or(0);

    card = card.child(
        NodeField::segmented(
            "dimension",
            NoiseDimension::ALL
                .iter()
                .map(|d| SegmentedOption::new(d.label()))
                .collect(),
            dim_idx,
        )
        .label("Dimension")
        .on_select({
            let view = view.clone();
            move |idx, _, cx| {
                if let Some(&dimension) = NoiseDimension::ALL.get(idx) {
                    let mut next = params;
                    next.dimension = dimension;
                    write_noise(&view, obj_id, next, false, cx);
                }
            }
        }),
    );
    if params.dimension == NoiseDimension::D3 {
        let z = driven_number(doc, obj_id, SocketKey::Z, params.z);
        card = card.child(noise_number(
            "z",
            "Z",
            z,
            f32::MIN..=f32::MAX,
            0.1,
            2,
            true,
            live_f32(view.clone(), obj_id, params, |next, value| next.z = value),
        ));
    }

    card = card.child(
        NodeField::dropdown_options(
            "kind",
            enum_dropdown_options(&NoiseKind::ALL, |item| item.as_str(), |item| item.label()),
            Some(SharedString::from(params.kind.as_str())),
        )
        .label("Kind")
        .on_select({
            let view = view.clone();
            move |val, _, cx| {
                let Some(kind) = NoiseKind::parse(val.as_ref()) else {
                    return;
                };
                let mut next = params;
                next.kind = kind;
                write_noise(&view, obj_id, next, false, cx);
            }
        }),
    );
    if show_worley {
        card = card
            .child(
                NodeField::dropdown_options(
                    "metric",
                    enum_dropdown_options(
                        &NoiseMetric::ALL,
                        |item| item.as_str(),
                        |item| item.label(),
                    ),
                    Some(SharedString::from(params.metric.as_str())),
                )
                .label("Metric")
                .on_select({
                    let view = view.clone();
                    move |val, _, cx| {
                        let Some(metric) = NoiseMetric::parse(val.as_ref()) else {
                            return;
                        };
                        let mut next = params;
                        next.metric = metric;
                        write_noise(&view, obj_id, next, false, cx);
                    }
                }),
            )
            .child(
                NodeField::dropdown_options(
                    "worley_feature",
                    enum_dropdown_options(
                        &WorleyFeature::ALL,
                        |item| item.as_str(),
                        |item| item.label(),
                    ),
                    Some(SharedString::from(params.worley_feature.as_str())),
                )
                .label("Feature")
                .on_select({
                    let view = view.clone();
                    move |val, _, cx| {
                        let Some(feature) = WorleyFeature::parse(val.as_ref()) else {
                            return;
                        };
                        let mut next = params;
                        next.worley_feature = feature;
                        write_noise(&view, obj_id, next, false, cx);
                    }
                }),
            )
            .child(noise_number(
                "jitter",
                "Jitter",
                params.jitter,
                0.0..=1.0,
                0.01,
                2,
                false,
                live_f32(view.clone(), obj_id, params, |next, value| {
                    next.jitter = value;
                }),
            ));
    }

    card = card.child(
        NodeField::dropdown_options(
            "fractal",
            enum_dropdown_options(
                &NoiseFractal::ALL,
                |item| item.as_str(),
                |item| item.label(),
            ),
            Some(SharedString::from(params.fractal.as_str())),
        )
        .label("Fractal")
        .on_select({
            let view = view.clone();
            move |val, _, cx| {
                let Some(fractal) = NoiseFractal::parse(val.as_ref()) else {
                    return;
                };
                let mut next = params;
                next.fractal = fractal;
                write_noise(&view, obj_id, next, false, cx);
            }
        }),
    );
    if show_octaves {
        let octaves = driven_int(
            doc,
            obj_id,
            SocketKey::OCTAVES,
            i32::from(params.octaves),
            1,
            12,
        );
        card = card
            .child(
                NodeField::int("octaves", octaves, 1..=12)
                    .label("Octaves")
                    .on_change(live_i32(view.clone(), obj_id, params, |next, value| {
                        next.octaves = value.clamp(1, 12) as u8;
                    })),
            )
            .child(noise_number(
                "lacunarity",
                "Lacunarity",
                driven_number(doc, obj_id, SocketKey::LACUNARITY, params.lacunarity),
                0.25..=8.0,
                0.05,
                2,
                false,
                live_f32(view.clone(), obj_id, params, |next, value| {
                    next.lacunarity = value;
                }),
            ))
            .child(noise_number(
                "persistence",
                "Persistence",
                driven_number(doc, obj_id, SocketKey::PERSISTENCE, params.persistence),
                0.0..=1.0,
                0.01,
                2,
                false,
                live_f32(view.clone(), obj_id, params, |next, value| {
                    next.persistence = value;
                }),
            ));
    }

    let shown_seed = if seed_driven {
        let raw = effective_scalar_input(doc, obj_id, SocketKey::SEED, params.seed as f32);
        NoiseParams::seed_from_number(f64::from(raw))
    } else {
        params.seed
    };

    card = card
        .child(noise_number(
            "scale",
            "Scale",
            driven_number(doc, obj_id, SocketKey::SCALE, params.scale),
            0.001..=4096.0,
            0.1,
            2,
            false,
            live_f32(view.clone(), obj_id, params, |next, value| {
                next.scale = value
            }),
        ))
        .child(
            NodeField::row("offset")
                .child(
                    noise_number(
                        "offset_x",
                        "X",
                        params.offset_x,
                        f32::MIN..=f32::MAX,
                        0.1,
                        2,
                        true,
                        live_f32(view.clone(), obj_id, params, |next, value| {
                            next.offset_x = value;
                        }),
                    )
                    .tooltip("Offset X"),
                )
                .child(
                    noise_number(
                        "offset_y",
                        "Y",
                        params.offset_y,
                        f32::MIN..=f32::MAX,
                        0.1,
                        2,
                        true,
                        live_f32(view.clone(), obj_id, params, |next, value| {
                            next.offset_y = value;
                        }),
                    )
                    .tooltip("Offset Y"),
                ),
        )
        .child(
            NodeField::row("seed")
                .child(
                    NodeField::int(
                        "seed",
                        i32::try_from(shown_seed).unwrap_or(i32::MAX),
                        0..=i32::MAX,
                    )
                    .label("Seed")
                    .on_change(live_i32(
                        view.clone(),
                        obj_id,
                        params,
                        |next, value| {
                            next.seed = value.max(0) as u32;
                        },
                    )),
                )
                .fixed_child(
                    NodeField::button("seed-random", "Random seed")
                        .icon("dice-5")
                        .icon_only(true)
                        .fill_width(false)
                        .disabled(seed_driven)
                        .tooltip("Random seed")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                let mut next = params;
                                next.seed = random_noise_seed(params.seed);
                                write_noise(&view, obj_id, next, false, cx);
                            }
                        }),
                ),
        )
        .child(
            NodeField::row("flags")
                .child(
                    NodeField::bool("tileable", params.tileable)
                        .label("Tileable")
                        .on_change(commit_bool(view.clone(), obj_id, params, |next, value| {
                            next.tileable = value;
                        })),
                )
                .child(
                    NodeField::bool("invert", params.invert)
                        .label("Invert")
                        .on_change(commit_bool(view.clone(), obj_id, params, |next, value| {
                            next.invert = value;
                        })),
                ),
        )
        .child(
            noise_number(
                "warp_strength",
                "Warp",
                driven_number(doc, obj_id, SocketKey::WARP_STRENGTH, params.warp_strength),
                -4.0..=4.0,
                0.01,
                2,
                true,
                live_f32(view.clone(), obj_id, params, |next, value| {
                    next.warp_strength = value;
                }),
            )
            .tooltip("Warp")
            .tooltip_description(
                "Shifts the pattern. A connected image warps from its pixels (mid-gray is zero offset); without one, the field warps itself.",
            ),
        );

    if show_warp_scale {
        card = card.child(noise_number(
            "warp_scale",
            "Warp scale",
            params.warp_scale,
            0.001..=4096.0,
            0.1,
            2,
            false,
            live_f32(view.clone(), obj_id, params, |next, value| {
                next.warp_scale = value;
            }),
        ));
    }

    card = card
        .child(noise_number(
            "contrast",
            "Contrast",
            driven_number(doc, obj_id, SocketKey::CONTRAST, params.contrast),
            0.0..=4.0,
            0.01,
            2,
            false,
            live_f32(view.clone(), obj_id, params, |next, value| {
                next.contrast = value;
            }),
        ))
        .child(noise_number(
            "brightness",
            "Brightness",
            driven_number(doc, obj_id, SocketKey::BRIGHTNESS, params.brightness),
            -1.0..=1.0,
            0.01,
            2,
            true,
            live_f32(view.clone(), obj_id, params, |next, value| {
                next.brightness = value;
            }),
        ))
        .child(
            NodeField::dropdown_options(
                "color_mode",
                enum_dropdown_options(
                    &NoiseColorMode::ALL,
                    |item| item.as_str(),
                    |item| item.label(),
                ),
                Some(SharedString::from(params.color_mode.as_str())),
            )
            .label("Color")
            .on_select({
                let view = view.clone();
                move |val, _, cx| {
                    let Some(color_mode) = NoiseColorMode::parse(val.as_ref()) else {
                        return;
                    };
                    let mut next = params;
                    next.color_mode = color_mode;
                    write_noise(&view, obj_id, next, false, cx);
                }
            }),
        );

    if params.color_mode == NoiseColorMode::ColorRamp {
        let palette = editor.themes.custom_palette_colors();
        card = card.child(
            NodeField::row("ramp_colors")
                .child(
                    noise_color_field(
                        "color_a",
                        "A",
                        params.color_a,
                        palette.clone(),
                        view,
                        obj_id,
                        params,
                        |next, color| next.color_a = color,
                    )
                    .tooltip("Color A"),
                )
                .child(
                    noise_color_field(
                        "color_b",
                        "B",
                        params.color_b,
                        palette,
                        view,
                        obj_id,
                        params,
                        |next, color| next.color_b = color,
                    )
                    .tooltip("Color B"),
                ),
        );
    }

    if image_wired {
        let text = match doc.wired_image_pixel_size(obj_id, SocketKey::IMAGE) {
            Some((width, height)) => format!("{width} × {height} from input"),
            None => "From input".to_string(),
        };
        card = card.child(NodeField::display("size", text).label("Size"));
    } else {
        let width = driven_int(
            doc,
            obj_id,
            SocketKey::WIDTH,
            params.width as i32,
            1,
            16_384,
        );
        let height = driven_int(
            doc,
            obj_id,
            SocketKey::HEIGHT,
            params.height as i32,
            1,
            16_384,
        );
        card = card.child(
            NodeField::row("size")
                .child(
                    NodeField::int("width", width, 1..=16_384)
                        .label("W")
                        .tooltip("Output width in pixels")
                        .on_change(live_i32(view.clone(), obj_id, params, |next, value| {
                            next.width = value.clamp(1, 16_384) as u32;
                        })),
                )
                .child(
                    NodeField::int("height", height, 1..=16_384)
                        .label("H")
                        .tooltip("Output height in pixels")
                        .on_change(live_i32(view.clone(), obj_id, params, |next, value| {
                            next.height = value.clamp(1, 16_384) as u32;
                        })),
                ),
        );
    }
    card
}

fn write_noise(
    view: &gpui::Entity<Editor>,
    obj_id: ObjectId,
    params: NoiseParams,
    live: bool,
    cx: &mut gpui::App,
) {
    view.update(cx, |this, cx| {
        let next = NodeParams::Noise(params);
        if live {
            this.preview_node_params(obj_id, next, cx);
        } else {
            this.commit_node_params(obj_id, next, cx);
        }
    });
}

fn live_f32(
    view: gpui::Entity<Editor>,
    obj_id: ObjectId,
    params: NoiseParams,
    set: impl Fn(&mut NoiseParams, f32) + 'static,
) -> impl Fn(f32, &mut gpui::Window, &mut gpui::App) + 'static {
    move |value, _, cx| {
        let mut next = params;
        set(&mut next, value);
        write_noise(&view, obj_id, next, true, cx);
    }
}

fn live_i32(
    view: gpui::Entity<Editor>,
    obj_id: ObjectId,
    params: NoiseParams,
    set: impl Fn(&mut NoiseParams, i32) + 'static,
) -> impl Fn(i32, &mut gpui::Window, &mut gpui::App) + 'static {
    move |value, _, cx| {
        let mut next = params;
        set(&mut next, value);
        write_noise(&view, obj_id, next, true, cx);
    }
}

fn commit_bool(
    view: gpui::Entity<Editor>,
    obj_id: ObjectId,
    params: NoiseParams,
    set: impl Fn(&mut NoiseParams, bool) + 'static,
) -> impl Fn(bool, &mut gpui::Window, &mut gpui::App) + 'static {
    move |value, _, cx| {
        let mut next = params;
        set(&mut next, value);
        write_noise(&view, obj_id, next, false, cx);
    }
}

fn driven_number(doc: &duckx_core::Document, id: ObjectId, socket: SocketKey, stored: f32) -> f32 {
    let value = effective_scalar_input(doc, id, socket, stored);
    if value.is_finite() { value } else { stored }
}

fn driven_int(
    doc: &duckx_core::Document,
    id: ObjectId,
    socket: SocketKey,
    stored: i32,
    min: i32,
    max: i32,
) -> i32 {
    driven_number(doc, id, socket, stored as f32)
        .round()
        .clamp(min as f32, max as f32) as i32
}

#[allow(clippy::too_many_arguments)]
fn noise_number(
    key: &'static str,
    label: &'static str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    precision: usize,
    signed: bool,
    on_change: impl Fn(f32, &mut gpui::Window, &mut gpui::App) + 'static,
) -> NodeFloat {
    let mut field = NodeField::float(key, value, range)
        .label(label)
        .step(step)
        .precision(precision)
        .on_change(on_change);
    if signed {
        field = field.signed(true);
    }
    field
}

#[allow(clippy::too_many_arguments)]
fn noise_color_field(
    key: &'static str,
    label: &'static str,
    stored: [u8; 4],
    palette: Vec<Color>,
    view: &gpui::Entity<Editor>,
    obj_id: ObjectId,
    params: NoiseParams,
    set: impl Fn(&mut NoiseParams, [u8; 4]) + 'static,
) -> NodeColor {
    let view_add = view.clone();
    let view_remove = view.clone();
    let view_change = view.clone();
    NodeField::color(
        key,
        Color::rgba8(stored[0], stored[1], stored[2], stored[3] as f32 / 255.0),
    )
    .label(label)
    .custom_colors(palette)
    .on_add_color(move |next, _, cx| {
        view_add.update(cx, |this, cx| {
            if this.themes.add_palette_color(next) {
                cx.notify();
            }
        });
    })
    .on_remove_color(move |next, _, cx| {
        view_remove.update(cx, |this, cx| {
            if this.themes.remove_palette_color(next) {
                cx.notify();
            }
        });
    })
    .on_change(move |next, _, cx| {
        let [r, g, b] = next.to_rgb8();
        let mut updated = params;
        set(
            &mut updated,
            [r, g, b, (next.a.clamp(0.0, 1.0) * 255.0).round() as u8],
        );
        write_noise(&view_change, obj_id, updated, true, cx);
    })
}

fn random_noise_seed(current: u32) -> u32 {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static SALT: AtomicU64 = AtomicU64::new(1);
    let n = SALT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let mixed = nanos
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .rotate_left((n as u32) & 31)
        ^ n.wrapping_mul(0x6C62_272E_07BB_0142);
    let mut seed = (mixed as u32) & 0x7fff_ffff;
    if seed == current & 0x7fff_ffff {
        seed = seed.wrapping_add(1) & 0x7fff_ffff;
    }
    seed
}

fn blend_mode_dropdown_items() -> Vec<DropdownItem> {
    let mut items = Vec::with_capacity(BlendMode::ALL.len() + BlendMode::GROUPS.len());
    for (group_idx, group) in BlendMode::GROUPS.iter().enumerate() {
        if group_idx > 0 {
            items.push(DropdownItem::separator());
        }
        for mode in *group {
            items.push(DropdownItem::option(mode.as_str(), mode.label()));
        }
    }
    items
}
