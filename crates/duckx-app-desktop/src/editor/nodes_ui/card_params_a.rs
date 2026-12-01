use super::*;

impl Editor {
    pub(super) fn populate_node_card_params_a(
        &self,
        mut card: NodeCard,
        ctx: &NodeCardParamCtx<'_>,
    ) -> NodeCard {
        let obj_id = ctx.obj_id;
        let node = ctx.node;
        let doc = ctx.doc;
        let view = ctx.view;
        let stage_bounds = ctx.stage_bounds;
        let zoom = ctx.zoom;
        let theme = ctx.theme;
        let density = ctx.density;
        match &node.params {
            NodeParams::Value { value } => {
                let val = *value;
                card = card.child(
                    NodeField::float(SocketKey::VALUE.as_str(), val, -10000.0..=10000.0)
                        .label("Value")
                        .step(1.0)
                        .precision(2)
                        .on_change({
                            let view = view.clone();
                            move |next, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Value { value: next },
                                        true,
                                        cx,
                                    );
                                });
                            }
                        }),
                );
            }
            NodeParams::Math { op, a, b } => {
                let op = *op;
                let a = *a;
                let b = *b;
                let result = effective_scalar_input(doc, obj_id, SocketKey::A, a);
                let rhs = effective_scalar_input(doc, obj_id, SocketKey::B, b);
                let evaluated = op.eval(result, rhs);
                let selected_idx = MathOp::ALL.iter().position(|x| *x == op).unwrap_or(0);
                card = card
                    .child(
                        NodeField::segmented(
                            "op",
                            MathOp::ALL.iter().copied().map(math_op_segment).collect(),
                            selected_idx,
                        )
                        .label("Op")
                        .show_label(false)
                        .on_select({
                            let view = view.clone();
                            move |idx, _, cx| {
                                if let Some(&next_op) = MathOp::ALL.get(idx) {
                                    view.update(cx, |this, cx| {
                                        this.set_node_math_op(obj_id, next_op, cx);
                                    });
                                }
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::A.as_str(), result, -10000.0..=10000.0)
                            .label("A")
                            .step(0.5)
                            .precision(2)
                            .on_change({
                                let view = view.clone();
                                move |next, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            NodeParams::Math { op, a: next, b },
                                            true,
                                            cx,
                                        );
                                    });
                                }
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::B.as_str(), rhs, -10000.0..=10000.0)
                            .label("B")
                            .step(0.5)
                            .precision(2)
                            .on_change({
                                let view = view.clone();
                                move |next, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            NodeParams::Math { op, a, b: next },
                                            true,
                                            cx,
                                        );
                                    });
                                }
                            }),
                    )
                    .child(
                        NodeField::display("result", format!("{evaluated:.2}"))
                            .label("Out")
                            .socket_type(gpui_duckx::SocketTypeUi::Number),
                    );
            }
            NodeParams::Invert { amount } => {
                let amount = *amount;
                let eff = effective_scalar_input(doc, obj_id, SocketKey::AMOUNT, amount);
                card = card.child(
                    NodeField::float(SocketKey::AMOUNT.as_str(), eff, 0.0..=100.0)
                        .label("Amount")
                        .unit("%")
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change({
                            let view = view.clone();
                            move |next, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Invert { amount: next },
                                        true,
                                        cx,
                                    );
                                });
                            }
                        }),
                );
            }
            NodeParams::Levels {
                in_black,
                in_white,
                gamma,
                out_black,
                out_white,
            } => {
                let ib = *in_black;
                let iw = *in_white;
                let gm = *gamma;
                let ob = *out_black;
                let ow = *out_white;
                let eff_ib = effective_scalar_input(doc, obj_id, SocketKey::IN_BLACK, ib);
                let eff_iw = effective_scalar_input(doc, obj_id, SocketKey::IN_WHITE, iw);
                let eff_gm = effective_scalar_input(doc, obj_id, SocketKey::GAMMA, gm);
                let eff_ob = effective_scalar_input(doc, obj_id, SocketKey::OUT_BLACK, ob);
                let eff_ow = effective_scalar_input(doc, obj_id, SocketKey::OUT_WHITE, ow);

                let mk_levels_field =
                    |key: SocketKey,
                     lbl: &'static str,
                     val: f32,
                     range: std::ops::RangeInclusive<f32>,
                     step: f32,
                     precision: usize,
                     update: fn(NodeParams, f32) -> NodeParams| {
                        let view = view.clone();
                        let cur = NodeParams::Levels {
                            in_black: ib,
                            in_white: iw,
                            gamma: gm,
                            out_black: ob,
                            out_white: ow,
                        };
                        NodeField::float(key.as_str(), val, range)
                            .label(lbl)
                            .step(step)
                            .precision(precision)
                            .on_change(move |next, _, cx| {
                                let next_params = update(cur.clone(), next);
                                view.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next_params, true, cx);
                                });
                            })
                    };

                card = card
                    .child(mk_levels_field(
                        SocketKey::IN_BLACK,
                        "In Black",
                        eff_ib,
                        0.0..=255.0,
                        1.0,
                        0,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_white,
                                gamma,
                                out_black,
                                out_white,
                                ..
                            } => NodeParams::Levels {
                                in_black: v,
                                in_white,
                                gamma,
                                out_black,
                                out_white,
                            },
                            other => other,
                        },
                    ))
                    .child(mk_levels_field(
                        SocketKey::IN_WHITE,
                        "In White",
                        eff_iw,
                        0.0..=255.0,
                        1.0,
                        0,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_black,
                                gamma,
                                out_black,
                                out_white,
                                ..
                            } => NodeParams::Levels {
                                in_black,
                                in_white: v,
                                gamma,
                                out_black,
                                out_white,
                            },
                            other => other,
                        },
                    ))
                    .child(mk_levels_field(
                        SocketKey::GAMMA,
                        "Gamma",
                        eff_gm,
                        0.01..=10.0,
                        0.05,
                        2,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_black,
                                in_white,
                                out_black,
                                out_white,
                                ..
                            } => NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma: v,
                                out_black,
                                out_white,
                            },
                            other => other,
                        },
                    ))
                    .child(mk_levels_field(
                        SocketKey::OUT_BLACK,
                        "Out Black",
                        eff_ob,
                        0.0..=255.0,
                        1.0,
                        0,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma,
                                out_white,
                                ..
                            } => NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma,
                                out_black: v,
                                out_white,
                            },
                            other => other,
                        },
                    ))
                    .child(mk_levels_field(
                        SocketKey::OUT_WHITE,
                        "Out White",
                        eff_ow,
                        0.0..=255.0,
                        1.0,
                        0,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma,
                                out_black,
                                ..
                            } => NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma,
                                out_black,
                                out_white: v,
                            },
                            other => other,
                        },
                    ));
            }
            NodeParams::ImageOutput(settings) => {
                let ui_scale = (zoom * node.content_scale).max(0.05);
                let action_theme = theme.scaled(ui_scale);
                let sink = self.nodes.sinks.get(&obj_id);
                let has_path = settings.auto_save_path.is_some();
                let path_missing = settings
                    .auto_save_path
                    .as_deref()
                    .is_some_and(|p| !resolve_auto_save_path(p, self.doc_io.path.as_deref()).1);
                let res_open =
                    self.nodes.output_popover == Some((obj_id, OutputPopoverKind::Resolution));
                let delay_open =
                    self.nodes.output_popover == Some((obj_id, OutputPopoverKind::Delay));

                let preview_content: AnyElement =
                    if let Some(image) = sink.and_then(|s| s.preview_image.clone()) {
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(ImageSource::Render(image))
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Contain),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                UiText::new("Connect image source")
                                    .xs()
                                    .muted()
                                    .theme(action_theme.clone()),
                            )
                            .into_any_element()
                    };

                card = card.child(
                    NodeField::preview("preview", preview_content)
                        .show_label(false)
                        .height(px(116.0))
                        .fill_height(node.height_locked)
                        .checkerboard(true),
                );

                // Minimal icon-only control row (`player-play`, `bolt`, `photo-scan`, `photo`, `device-floppy`, `folder`/`folder-x`).
                let settings_clone = settings.clone();
                let play_btn = Button::icon_square("player-play")
                    .id(SharedString::from(format!("out-play-{}", node_key(obj_id))))
                    .small()
                    .tooltip("Process Output Image")
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.trigger_sink_process(obj_id, window, cx);
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let auto_btn = Button::icon_square("bolt")
                    .id(SharedString::from(format!("out-auto-{}", node_key(obj_id))))
                    .small()
                    .selected(settings.auto_enabled)
                    .tooltip(if delay_open {
                        format!(
                            "Auto Process: {} ms (configure below)",
                            settings.auto_delay_ms
                        )
                    } else {
                        format!(
                            "Auto Process ({} ms — click to configure)",
                            settings.auto_delay_ms
                        )
                    })
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                let target = (obj_id, OutputPopoverKind::Delay);
                                this.nodes.output_popover =
                                    if this.nodes.output_popover == Some(target) {
                                        None
                                    } else {
                                        Some(target)
                                    };
                                cx.notify();
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let res_btn = Button::icon_square("photo-scan")
                    .id(SharedString::from(format!("out-res-{}", node_key(obj_id))))
                    .small()
                    .selected(res_open)
                    .tooltip(format!("Preview Resolution: {}", settings.preview.label()))
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                let target = (obj_id, OutputPopoverKind::Resolution);
                                this.nodes.output_popover =
                                    if this.nodes.output_popover == Some(target) {
                                        None
                                    } else {
                                        Some(target)
                                    };
                                cx.notify();
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let place_armed = self
                    .nodes
                    .output_place
                    .as_ref()
                    .is_some_and(|place| place.sink_id == obj_id);
                let can_place = sink
                    .and_then(|state| state.preview_image.as_ref())
                    .is_some();
                let place_btn = Button::icon_square("photo")
                    .id(SharedString::from(format!(
                        "out-place-{}",
                        node_key(obj_id)
                    )))
                    .small()
                    .selected(place_armed)
                    .disabled(!can_place)
                    .tooltip(if !can_place {
                        "Process the image before placing".to_string()
                    } else if place_armed {
                        "Click the canvas to place · Esc cancels".to_string()
                    } else {
                        "Place".to_string()
                    })
                    .on_click({
                        let view = view.clone();
                        let sb = stage_bounds.clone();
                        move |window, cx| {
                            let screen = to_stage_vec2(window.mouse_position(), &sb);
                            view.update(cx, |this, cx| {
                                this.begin_output_image_place(obj_id, screen, window, cx);
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let save_disabled = !has_path || path_missing;
                let save_btn = Button::icon_square("device-floppy")
                    .id(SharedString::from(format!("out-save-{}", node_key(obj_id))))
                    .small()
                    .selected(settings.auto_save_enabled && !save_disabled)
                    .disabled(save_disabled)
                    .tooltip(if save_disabled {
                        "Auto-Save (choose a valid output path first)"
                    } else if settings.auto_save_enabled {
                        "Auto-Save Enabled (saves full resolution on every process)"
                    } else {
                        "Auto-Save Disabled"
                    })
                    .on_click({
                        let view = view.clone();
                        let mut next_settings = settings_clone.clone();
                        next_settings.auto_save_enabled = !next_settings.auto_save_enabled;
                        move |_, cx| {
                            if save_disabled {
                                return;
                            }
                            view.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ImageOutput(next_settings.clone()),
                                    false,
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let folder_icon = if path_missing { "folder-x" } else { "folder" };
                let path_tip = match (&settings.auto_save_path, path_missing) {
                    (Some(p), true) => {
                        format!("Missing folder: {p} (click to pick an existing folder)")
                    }
                    (Some(p), false) => format!("Output path: {p}"),
                    (None, _) => "Choose Output File Path...".to_string(),
                };
                let path_btn = Button::icon_square(folder_icon)
                    .id(SharedString::from(format!("out-path-{}", node_key(obj_id))))
                    .small()
                    .danger(path_missing)
                    .selected(has_path && !path_missing)
                    .tooltip(path_tip)
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.prompt_output_save_path(obj_id, window, cx);
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let mut actions_row = div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(action_theme
                        .frame
                        .gap(gpui_duckx::FrameTier::Small)
                        .max(1.5)));
                if self.nodes.output_place.is_none() {
                    actions_row = actions_row
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                }
                let actions_row = actions_row
                    .child(play_btn)
                    .child(auto_btn)
                    .child(res_btn)
                    .child(place_btn)
                    .child(save_btn)
                    .child(path_btn);

                card = card.child(NodeField::custom("output-actions", actions_row));

                // Status / progress line.
                if let Some(sink) = sink {
                    match &sink.eval_state {
                        SinkEvalUiState::Queued => {
                            card = card.child(NodeField::status(
                                "state",
                                NodeStatusKind::Info,
                                "Queued…",
                            ));
                        }
                        SinkEvalUiState::Running { progress, stage } => {
                            card = card.child(
                                NodeField::progress("progress", *progress)
                                    .label(stage.clone())
                                    .show_label(true)
                                    .show_percent(true),
                            );
                        }
                        SinkEvalUiState::Cancelled => {
                            card = card.child(NodeField::status(
                                "state",
                                NodeStatusKind::Warning,
                                "Cancelled (Auto paused)",
                            ));
                        }
                        SinkEvalUiState::Error(err) => {
                            card = card.child(NodeField::status(
                                "state",
                                NodeStatusKind::Error,
                                err.clone(),
                            ));
                        }
                        SinkEvalUiState::Idle => {
                            if let Some((pw, ph)) = sink.preview_dims {
                                let label = if let Some((fw, fh)) = sink.full_dims {
                                    if (pw, ph) != (fw, fh) {
                                        format!(
                                            "{}{}x{} (full {fw}x{fh})",
                                            if sink.dirty { "Stale • " } else { "" },
                                            pw,
                                            ph
                                        )
                                    } else {
                                        format!(
                                            "{}{fw}x{fh}{}",
                                            if sink.dirty { "Stale • " } else { "" },
                                            sink.last_elapsed_ms
                                                .map(|ms| format!(" • {ms}ms"))
                                                .unwrap_or_default()
                                        )
                                    }
                                } else {
                                    format!("{pw}x{ph}")
                                };
                                card =
                                    card.child(NodeField::display("info", label).show_label(false));
                            }
                        }
                    }
                }
            }
            NodeParams::Output => {
                let text = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::INPUT));
                card = card.child(NodeField::display("out", text).label("Value"));
            }
            NodeParams::ImageInput { source } => {
                let source = source.clone();
                let size_label = match doc.eval_lightweight_output(obj_id, SocketKey::VECTOR) {
                    Some(duckx_core::ScalarValue::Vec2(w, h)) => {
                        format!("{:.0}×{:.0}", w, h)
                    }
                    _ => "—".to_string(),
                };
                let v_path = view.clone();
                let v_browse = view.clone();
                let v_reload = view.clone();
                card = card
                    .child(
                        NodeField::file_path("source", source.clone())
                            .label("File")
                            .placeholder("Choose an image file…")
                            .filters(vec![NodeFileFilter::new(
                                "Images",
                                ["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico"],
                            )])
                            .on_change(move |next, _, cx| {
                                v_path.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ImageInput { source: next },
                                        true,
                                        cx,
                                    );
                                });
                            })
                            .on_browse(move |window, cx| {
                                v_browse.update(cx, |this, cx| {
                                    this.prompt_image_input_file(obj_id, window, cx);
                                });
                            })
                            .on_reload(move |_, cx| {
                                v_reload.update(cx, |_, cx| cx.notify());
                            }),
                    )
                    .child(NodeField::display("size", size_label).label("Size"));
            }
            NodeParams::Blank {
                width,
                height,
                unit,
                ppi,
                background,
                r,
                g,
                b,
            } => {
                let (stored_w, stored_h, stored_unit, stored_ppi, stored_bg, r, g, b) =
                    (*width, *height, *unit, *ppi, *background, *r, *g, *b);
                let (width, height, unit, ppi, background) = match doc.resolved_blank_params(obj_id)
                {
                    Some(NodeParams::Blank {
                        width,
                        height,
                        unit,
                        ppi,
                        background,
                        ..
                    }) => (width, height, unit, ppi, background),
                    _ => (stored_w, stored_h, stored_unit, stored_ppi, stored_bg),
                };
                let (min_len, max_len) = unit.length_bounds(ppi);
                let (decimals, step) = match unit {
                    BlankUnit::Pixels => (0usize, 1.0),
                    BlankUnit::Inches | BlankUnit::Centimeters => (3usize, 0.01),
                };
                let (pw, ph) = (unit.pixel_edge(width, ppi), unit.pixel_edge(height, ppi));
                let vw = view.clone();
                let vh = view.clone();
                let vu = view.clone();
                let vp = view.clone();
                let vb = view.clone();
                let vc = view.clone();
                card = card
                    .child(
                        NodeField::float("width", width, min_len..=max_len)
                            .label("Width")
                            .step(step)
                            .precision(decimals)
                            .tooltip("Page width in the selected unit")
                            .on_change(move |next, _, cx| {
                                let next = blank_length_to_stored(
                                    next, unit, stored_unit, ppi, stored_ppi,
                                );
                                vw.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        blank_params(
                                            (next, stored_h),
                                            stored_unit,
                                            stored_ppi,
                                            stored_bg,
                                            (r, g, b),
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float("height", height, min_len..=max_len)
                            .label("Height")
                            .step(step)
                            .precision(decimals)
                            .tooltip("Page height in the selected unit")
                            .on_change(move |next, _, cx| {
                                let next = blank_length_to_stored(
                                    next, unit, stored_unit, ppi, stored_ppi,
                                );
                                vh.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        blank_params(
                                            (stored_w, next),
                                            stored_unit,
                                            stored_ppi,
                                            stored_bg,
                                            (r, g, b),
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::dropdown_options(
                            "unit",
                            enum_dropdown_options(&BlankUnit::ALL, |u| u.as_str(), |u| u.label()),
                            Some(SharedString::from(unit.as_str())),
                        )
                        .label("Unit")
                        .tooltip("Switching units keeps the same pixel size")
                        .on_select(move |val, _, cx| {
                            let Some(next_unit) = BlankUnit::parse(val.as_ref()) else {
                                return;
                            };
                            let next_w =
                                BlankUnit::convert(stored_w, stored_unit, next_unit, stored_ppi);
                            let next_h =
                                BlankUnit::convert(stored_h, stored_unit, next_unit, stored_ppi);
                            vu.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    blank_params(
                                        (next_w, next_h),
                                        next_unit,
                                        stored_ppi,
                                        stored_bg,
                                        (r, g, b),
                                    ),
                                    false,
                                    cx,
                                );
                            });
                        }),
                    )
                    .child(
                        NodeField::int(
                            "ppi",
                            ppi.round() as i32,
                            BlankUnit::MIN_PPI as i32..=BlankUnit::MAX_PPI as i32,
                        )
                        .label("Resolution")
                        .tooltip(
                            "Pixels per inch. Changes the bitmap when the unit is inches or centimeters",
                        )
                        .on_change(move |next, _, cx| {
                            vp.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    blank_params(
                                        (stored_w, stored_h),
                                        stored_unit,
                                        next as f32,
                                        stored_bg,
                                        (r, g, b),
                                    ),
                                    true,
                                    cx,
                                );
                            });
                        }),
                    )
                    .child(
                        NodeField::dropdown_options(
                            "background",
                            enum_dropdown_options(
                                &BlankBackground::ALL,
                                |bg| bg.as_str(),
                                |bg| bg.label(),
                            ),
                            Some(SharedString::from(background.as_str())),
                        )
                        .label("Background")
                        .tooltip("White, black, a custom color, or fully transparent")
                        .on_select(move |val, _, cx| {
                            let Some(next_bg) = BlankBackground::parse(val.as_ref()) else {
                                return;
                            };
                            vb.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    blank_params(
                                        (stored_w, stored_h),
                                        stored_unit,
                                        stored_ppi,
                                        next_bg,
                                        (r, g, b),
                                    ),
                                    false,
                                    cx,
                                );
                            });
                        }),
                    );
                if background == BlankBackground::Custom {
                    let color = Color::rgb8(
                        r.round().clamp(0.0, 255.0) as u8,
                        g.round().clamp(0.0, 255.0) as u8,
                        b.round().clamp(0.0, 255.0) as u8,
                    );
                    card = card.child(
                        NodeField::color("color", color)
                            .label("Color")
                            .tooltip("Custom page color. Kept when you switch background")
                            .custom_colors(self.themes.custom_palette_colors())
                            .on_add_color({
                                let view = vc.clone();
                                move |next, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if this.themes.add_palette_color(next) {
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .on_remove_color({
                                let view = vc.clone();
                                move |next, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if this.themes.remove_palette_color(next) {
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .on_change(move |next, _, cx| {
                                let [nr, ng, nb] = next.to_rgb8();
                                vc.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        blank_params(
                                            (stored_w, stored_h),
                                            stored_unit,
                                            stored_ppi,
                                            stored_bg,
                                            (nr as f32, ng as f32, nb as f32),
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
                }
                card = card.child(
                    NodeField::display("pixels", format!("{pw} × {ph} px"))
                        .label("Pixels")
                        .mono(true),
                );
            }
            _ => {}
        }
        card
    }
}
