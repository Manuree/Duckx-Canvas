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
            NodeParams::Math { .. } => {
                card = self.populate_math_card(card, obj_id, &node.params, doc, view);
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
                let auto_save_open =
                    self.nodes.output_popover == Some((obj_id, OutputPopoverKind::AutoSave));
                let has_image_input = doc.effective_input(obj_id, SocketKey::IMAGE).is_some();
                let external_image_preview =
                    !doc.connected_image_preview_targets(obj_id).is_empty();
                let save_path_invalid = !has_path || path_missing;
                let pair_gap = px(action_theme.frame.radius_min.max(1.0));

                if !external_image_preview {
                    let cached_preview_asset = doc.output_preview(obj_id);
                    let display_image = sink
                        .and_then(|s| s.preview_image.clone())
                        .or_else(|| cached_preview_asset.and_then(|aid| self.images.uploaded(aid)));
                    let preview_content: AnyElement = if let Some(image) = display_image {
                        let edge_pad = crate::images::gpu_image_edge_pad(&image);
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                ClampedImage::new(image)
                                    .edge_pad(edge_pad)
                                    .object_fit(gpui::ObjectFit::Contain),
                            )
                            .into_any_element()
                    } else {
                        let placeholder_text = if !has_image_input {
                            "Connect image source"
                        } else if sink.is_some_and(|s| s.active_preview.is_some()) {
                            "Rendering preview…"
                        } else if cached_preview_asset.is_some() {
                            "Loading cached preview…"
                        } else if sink.is_some_and(|s| s.needs_hydration) {
                            "Queued for preview…"
                        } else {
                            "Click Process to render"
                        };
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                UiText::new(placeholder_text)
                                    .xs()
                                    .muted()
                                    .theme(action_theme.clone()),
                            )
                            .into_any_element()
                    };

                    let mut preview = NodeField::preview("preview", preview_content)
                        .show_label(false)
                        .checkerboard(true);
                    if let Some(height) = ctx.pin_preview {
                        preview = preview.height(px(height));
                    } else {
                        preview = preview.height(px(116.0)).fill_height(node.height_locked);
                    }
                    card = card.child(preview);
                }

                // Minimal icon-only control row: `[Process][Auto Process]`, `photo-scan`, `photo`, `[Save][Auto Save]`, `folder`/`folder-x`.
                let make_output_popover =
                    |pop_id: String,
                     trigger: Button,
                     open: bool,
                     kind: OutputPopoverKind,
                     placement: PopoverPlacement| {
                        let children = if open {
                            self.build_output_popover_children(
                                obj_id, kind, settings, view, theme, density,
                            )
                        } else {
                            Vec::new()
                        };
                        Popover::new(SharedString::from(pop_id))
                            .trigger(trigger)
                            .open(open)
                            .placement(placement)
                            .width(px(236.0))
                            .col()
                            .on_close({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        if this.nodes.output_popover == Some((obj_id, kind)) {
                                            this.nodes.output_popover = None;
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density)
                            .children(children)
                    };

                let play_btn = Button::icon_square("player-play")
                    .id(SharedString::from(format!("out-play-{}", node_key(obj_id))))
                    .small()
                    .selected(settings.auto_enabled)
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

                let auto_process_btn = Button::icon_square("dots-vertical")
                    .id(SharedString::from(format!("out-auto-{}", node_key(obj_id))))
                    .small()
                    .selected(settings.auto_enabled || delay_open)
                    .tooltip(if settings.auto_enabled {
                        format!(
                            "Auto Process: On ({} ms — click to configure)",
                            settings.auto_delay_ms
                        )
                    } else {
                        format!(
                            "Auto Process: Off ({} ms — click to configure)",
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

                let auto_process_popover = make_output_popover(
                    format!("out-auto-pop-{}", node_key(obj_id)),
                    auto_process_btn,
                    delay_open,
                    OutputPopoverKind::Delay,
                    PopoverPlacement::BottomLeft,
                );

                let process_group = div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(pair_gap)
                    .child(play_btn)
                    .child(auto_process_popover);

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

                let res_popover = make_output_popover(
                    format!("out-res-pop-{}", node_key(obj_id)),
                    res_btn,
                    res_open,
                    OutputPopoverKind::Resolution,
                    PopoverPlacement::BottomCenter,
                );

                let place_armed = self
                    .nodes
                    .output_place
                    .as_ref()
                    .is_some_and(|place| place.sink_id == obj_id);
                let can_place = sink.is_some_and(|state| {
                    state.preview_image.is_some()
                        || (state.preview_rgba.is_some() && state.preview_dims.is_some())
                });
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
                        "Place · Shift+Click connects socket".to_string()
                    })
                    .on_click({
                        let view = view.clone();
                        let sb = stage_bounds.clone();
                        move |window, cx| {
                            let screen = to_stage_vec2(window.mouse_position(), &sb);
                            let connect = window.modifiers().shift;
                            view.update(cx, |this, cx| {
                                this.begin_output_image_place(obj_id, screen, connect, window, cx);
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let save_btn = Button::icon_square("device-floppy")
                    .id(SharedString::from(format!("out-save-{}", node_key(obj_id))))
                    .small()
                    .selected(settings.auto_save_enabled && !save_path_invalid)
                    .disabled(!has_image_input)
                    .tooltip(if !has_image_input {
                        "Connect an image source before saving".to_string()
                    } else if settings.auto_save_enabled && !save_path_invalid {
                        "Save Output Image now (Auto-Save On)".to_string()
                    } else if let (Some(p), false) = (&settings.auto_save_path, path_missing) {
                        format!("Save Output Image ({p})")
                    } else if path_missing {
                        "Save Output Image… (output folder missing)".to_string()
                    } else {
                        "Save Output Image…".to_string()
                    })
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            if !has_image_input {
                                return;
                            }
                            view.update(cx, |this, cx| {
                                this.trigger_sink_save(obj_id, window, cx);
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let auto_save_btn = Button::icon_square("dots-vertical")
                    .id(SharedString::from(format!(
                        "out-auto-save-{}",
                        node_key(obj_id)
                    )))
                    .small()
                    .selected((settings.auto_save_enabled && !save_path_invalid) || auto_save_open)
                    .tooltip(if save_path_invalid {
                        "Auto-Save: Off (choose a valid output path to enable)"
                    } else if settings.auto_save_enabled {
                        "Auto-Save: On (saves full resolution on edits or manual process)"
                    } else {
                        "Auto-Save: Off (click to configure)"
                    })
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                let target = (obj_id, OutputPopoverKind::AutoSave);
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

                let auto_save_popover = make_output_popover(
                    format!("out-auto-save-pop-{}", node_key(obj_id)),
                    auto_save_btn,
                    auto_save_open,
                    OutputPopoverKind::AutoSave,
                    PopoverPlacement::BottomRight,
                );

                let save_group = div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(pair_gap)
                    .child(save_btn)
                    .child(auto_save_popover);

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
                    .child(process_group)
                    .child(res_popover)
                    .child(place_btn)
                    .child(save_group)
                    .child(path_btn);

                card = card.child(NodeField::custom("output-actions", actions_row));

                let format_options: Vec<DropdownOption> = OutputImageFormat::ALL
                    .into_iter()
                    .map(|fmt| {
                        let mut opt = DropdownOption::new(fmt.as_str(), fmt.label())
                            .icon(fmt.icon())
                            .trailing(format!(".{}", fmt.extension()));
                        match fmt {
                            OutputImageFormat::Tiff => {
                                opt = opt.description("Multi-channel · Custom alpha");
                            }
                            OutputImageFormat::Exr => {
                                opt = opt.description("HDR · Custom channels");
                            }
                            OutputImageFormat::Tga => {
                                opt = opt.description("Targa · Game textures");
                            }
                            OutputImageFormat::Qoi => {
                                opt = opt.description("Fast lossless RGBA");
                            }
                            OutputImageFormat::Hdr => {
                                opt = opt.description("Radiance RGBE · HDRI");
                            }
                            OutputImageFormat::Pnm => {
                                opt = opt.description("Netpbm · PPM / PAM");
                            }
                            _ => {}
                        }
                        opt
                    })
                    .collect();
                let format_field =
                    NodeField::dropdown_options(
                        "format",
                        format_options,
                        Some(SharedString::from(settings.format.as_str())),
                    )
                    .show_label(false)
                    .icon(settings.format.icon())
                    .menu_width(px(210.0 * ui_scale))
                    .tooltip("Output file format (switching updates the save extension)")
                    .on_select({
                        let view = view.clone();
                        move |val, _, cx| {
                            let Some(next_fmt) = OutputImageFormat::parse(val.as_ref()) else {
                                return;
                            };
                            view.update(cx, |this, cx| {
                                this.set_output_format(obj_id, next_fmt, cx);
                            });
                        }
                    });

                let name_wired = doc.effective_input(obj_id, SocketKey::NAME).is_some();
                let effective_name = if name_wired {
                    doc.output_file_name(obj_id).unwrap_or_default()
                } else {
                    settings.file_name.clone()
                };
                let name_field =
                    NodeField::string("file-name", effective_name)
                        .show_label(false)
                        .icon("file-text")
                        .placeholder("File name")
                        .max_len(120)
                        .dimmed(name_wired)
                        .tooltip(if name_wired {
                            "File name comes from the connected Name input"
                        } else {
                            "Saved file name (without extension). Connect Name to drive it"
                        })
                        .on_change({
                            let view = view.clone();
                            let settings = settings.clone();
                            move |next, _, cx| {
                                if name_wired {
                                    return;
                                }
                                let mut next_settings = settings.clone();
                                next_settings.auto_save_path = next_settings
                                    .auto_save_path
                                    .as_deref()
                                    .map(|p| {
                                        duckx_core::OutputSettings::path_with_file_name(
                                            std::path::Path::new(p),
                                            &next,
                                        )
                                        .to_string_lossy()
                                        .into_owned()
                                    });
                                next_settings.file_name = next;
                                view.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ImageOutput(next_settings),
                                        true,
                                        cx,
                                    );
                                });
                            }
                        });
                card = card.child(
                    NodeField::row("output-name-format")
                        .child(name_field)
                        .fixed_child(format_field),
                );
                // Status / progress line.
                let mut showed_idle_dims = false;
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
                            if let Some(pw_ph) = sink.preview_dims {
                                showed_idle_dims = true;
                                let info = format_output_image_info(
                                    pw_ph,
                                    sink.full_dims,
                                    sink.dirty,
                                    sink.last_elapsed_ms,
                                    sink.has_transparency,
                                    &sink.extra_channel_names,
                                );
                                card = card.child(
                                    NodeField::display("info", info.summary)
                                        .show_label(false)
                                        .tooltip(info.tooltip),
                                );
                                if let Some(ch_detail) = info.channels_detail {
                                    let sizes = action_theme.control_sizes(density);
                                    let detail_box = gpui::div()
                                        .w_full()
                                        .min_w_0()
                                        .px(px(sizes.inset_x_compact))
                                        .py(px(3.0 * ui_scale))
                                        .rounded(px(action_theme
                                            .frame
                                            .radius(gpui_duckx::FrameTier::Small)))
                                        .bg(gpui_duckx::to_hsla(action_theme.field.bg))
                                        .border_1()
                                        .border_color(gpui_duckx::to_hsla(
                                            action_theme.field.border,
                                        ))
                                        .child(
                                            UiText::new(ch_detail)
                                                .xs()
                                                .mono()
                                                .secondary()
                                                .theme(action_theme.clone()),
                                        );
                                    card =
                                        card.child(NodeField::custom("channels-info", detail_box));
                                }
                            }
                            if !sink.extra_channel_names.is_empty()
                                && !settings.format.supports_custom_channels()
                            {
                                card = card.child(NodeField::status(
                                    "ch-fmt-warn",
                                    NodeStatusKind::Warning,
                                    format!(
                                        "{} drops custom channels (use TIFF or EXR)",
                                        settings.format.label()
                                    ),
                                ));
                            }
                        }
                    }
                }
                if external_image_preview
                    && !has_image_input
                    && !showed_idle_dims
                    && sink.is_none_or(|s| matches!(s.eval_state, SinkEvalUiState::Idle))
                {
                    card = card.child(NodeField::status(
                        "state",
                        NodeStatusKind::Info,
                        "Connect image source",
                    ));
                }
            }
            NodeParams::Output => {
                let text = match doc.eval_lightweight_output(obj_id, SocketKey::INPUT) {
                    Some(duckx_core::ScalarValue::Text(s)) => {
                        let flat = s.replace("\r\n", " ↵ ").replace(['\n', '\r'], " ↵ ");
                        if flat.chars().count() > 160 {
                            let mut out: String = flat.chars().take(160).collect();
                            out.push('…');
                            out
                        } else if flat.is_empty() {
                            "—".to_string()
                        } else {
                            flat
                        }
                    }
                    Some(val) => scalar_display(Some(val)),
                    None => doc
                        .effective_input(obj_id, SocketKey::INPUT)
                        .and_then(|(src, sock)| doc.eval_color_output(src, sock))
                        .map(|c| {
                            duckx_core::eval_to_text_color(
                                [c.r, c.g, c.b, c.a],
                                if c.a < 0.999 {
                                    duckx_core::ToTextColorFormat::HexAlpha
                                } else {
                                    duckx_core::ToTextColorFormat::Hex
                                },
                            )
                        })
                        .unwrap_or_else(|| "—".to_string()),
                };
                card = card.child(NodeField::display("out", text).label("Value"));
            }
            NodeParams::ImageInput { source } => {
                let source = source.clone();
                let size_label = match doc.image_input_pixel_size(&source) {
                    Some((w, h)) => format!("{w}×{h}"),
                    None => "—".to_string(),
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
                                [
                                    "png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "tif",
                                    "tiff", "exr",
                                ],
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
                            .on_reload({
                                let reload_source = source.clone();
                                move |_, cx| {
                                    v_reload.update(cx, |this, cx| {
                                        this.images.invalidate_path_metadata(&reload_source);
                                        cx.notify();
                                    });
                                }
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
                gradient,
            } => {
                let stored_gradient = gradient.clone();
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
                            .on_change({
                                let stored_gradient = stored_gradient.clone();
                                move |next, _, cx| {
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
                                                stored_gradient.clone(),
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }
                            }),
                    )
                    .child(
                        NodeField::float("height", height, min_len..=max_len)
                            .label("Height")
                            .step(step)
                            .precision(decimals)
                            .tooltip("Page height in the selected unit")
                            .on_change({
                                let stored_gradient = stored_gradient.clone();
                                move |next, _, cx| {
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
                                                stored_gradient.clone(),
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }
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
                        .on_select({
                            let stored_gradient = stored_gradient.clone();
                            move |val, _, cx| {
                                let Some(next_unit) = BlankUnit::parse(val.as_ref()) else {
                                    return;
                                };
                                let next_w = BlankUnit::convert(
                                    stored_w,
                                    stored_unit,
                                    next_unit,
                                    stored_ppi,
                                );
                                let next_h = BlankUnit::convert(
                                    stored_h,
                                    stored_unit,
                                    next_unit,
                                    stored_ppi,
                                );
                                vu.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        blank_params(
                                            (next_w, next_h),
                                            next_unit,
                                            stored_ppi,
                                            stored_bg,
                                            (r, g, b),
                                            stored_gradient.clone(),
                                        ),
                                        false,
                                        cx,
                                    );
                                });
                            }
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
                        .on_change({
                            let stored_gradient = stored_gradient.clone();
                            move |next, _, cx| {
                                vp.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        blank_params(
                                            (stored_w, stored_h),
                                            stored_unit,
                                            next as f32,
                                            stored_bg,
                                            (r, g, b),
                                            stored_gradient.clone(),
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }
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
                        .tooltip("White, black, a custom color, a linear gradient, or fully transparent")
                        .on_select({
                            let stored_gradient = stored_gradient.clone();
                            move |val, _, cx| {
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
                                            stored_gradient.clone(),
                                        ),
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    );
                if matches!(
                    background,
                    BlankBackground::Custom | BlankBackground::Gradient
                ) {
                    let gradient_mode = background == BlankBackground::Gradient;
                    let fill = if gradient_mode {
                        ColorFill::from(blank_gradient_to_linear(&stored_gradient))
                    } else {
                        ColorFill::from(Color::rgb8(
                            r.round().clamp(0.0, 255.0) as u8,
                            g.round().clamp(0.0, 255.0) as u8,
                            b.round().clamp(0.0, 255.0) as u8,
                        ))
                    };
                    let (field_key, field_label, field_tip) = if gradient_mode {
                        (
                            "gradient",
                            "Gradient",
                            "Linear gradient across the page. Kept when you switch background",
                        )
                    } else {
                        (
                            "color",
                            "Color",
                            "Custom page color. Switch to a gradient from this picker. Kept when you switch background",
                        )
                    };
                    card = card.child(
                        NodeField::color_fill(field_key, fill)
                            .state_key("fill")
                            .label(field_label)
                            .tooltip(field_tip)
                            .custom_colors(self.themes.custom_palette_colors())
                            .custom_gradients(self.themes.custom_palette_gradients())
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
                            .on_add_gradient({
                                let view = vc.clone();
                                move |next, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if this.themes.add_palette_gradient(next) {
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .on_remove_gradient({
                                let view = vc.clone();
                                move |next, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if this.themes.remove_palette_gradient(&next) {
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .on_fill_change({
                                let view = vc.clone();
                                let stored_gradient = stored_gradient.clone();
                                move |next, _, cx| {
                                    let (next_bg, rgb, next_gradient) = match next {
                                        ColorFill::Solid(color) => {
                                            let [nr, ng, nb] = color.to_rgb8();
                                            (
                                                BlankBackground::Custom,
                                                (nr as f32, ng as f32, nb as f32),
                                                stored_gradient.clone(),
                                            )
                                        }
                                        ColorFill::LinearGradient(next) => (
                                            BlankBackground::Gradient,
                                            (r, g, b),
                                            linear_to_blank_gradient(&next),
                                        ),
                                        ColorFill::RadialGradient(next) => (
                                            BlankBackground::Gradient,
                                            (r, g, b),
                                            linear_to_blank_gradient(&next.to_linear(90.0)),
                                        ),
                                        ColorFill::ConicGradient(next) => (
                                            BlankBackground::Gradient,
                                            (r, g, b),
                                            linear_to_blank_gradient(&next.to_linear(90.0)),
                                        ),
                                        ColorFill::DiamondGradient(next) => (
                                            BlankBackground::Gradient,
                                            (r, g, b),
                                            linear_to_blank_gradient(&next.to_linear(90.0)),
                                        ),
                                        ColorFill::FreeformGradient(next) => (
                                            BlankBackground::Gradient,
                                            (r, g, b),
                                            linear_to_blank_gradient(&next.to_linear(90.0)),
                                        ),
                                    };
                                    view.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            blank_params(
                                                (stored_w, stored_h),
                                                stored_unit,
                                                stored_ppi,
                                                next_bg,
                                                rgb,
                                                next_gradient,
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct OutputImageInfoDisplay {
    summary: String,
    channels_detail: Option<String>,
    tooltip: String,
}

fn format_output_image_info(
    (pw, ph): (u32, u32),
    full_dims: Option<(u32, u32)>,
    dirty: bool,
    elapsed_ms: Option<u64>,
    has_transparency: bool,
    extra_channel_names: &[String],
) -> OutputImageInfoDisplay {
    let base_label = if has_transparency { "RGBA" } else { "RGB" };
    let total_channels = 3 + usize::from(has_transparency) + extra_channel_names.len();
    let stale_prefix = if dirty { "Stale • " } else { "" };

    let (dims_part, elapsed_part) = if let Some((fw, fh)) = full_dims {
        if (pw, ph) != (fw, fh) {
            (
                format!("{stale_prefix}{pw}x{ph} (full {fw}x{fh})"),
                String::new(),
            )
        } else {
            (
                format!("{stale_prefix}{fw}x{fh}"),
                elapsed_ms
                    .map(|ms| format!(" • {ms}ms"))
                    .unwrap_or_default(),
            )
        }
    } else {
        (format!("{stale_prefix}{pw}x{ph}"), String::new())
    };

    if extra_channel_names.is_empty() {
        let summary = format!("{dims_part} • {total_channels} ch ({base_label}){elapsed_part}");
        OutputImageInfoDisplay {
            tooltip: summary.clone(),
            summary,
            channels_detail: None,
        }
    } else {
        let summary = format!("{dims_part} • {total_channels} ch{elapsed_part}");
        let joined = extra_channel_names.join(", ");
        let channels_detail = format!("{base_label} + {joined}");
        let tooltip =
            format!("{dims_part} • {total_channels} ch ({channels_detail}){elapsed_part}");
        OutputImageInfoDisplay {
            summary,
            channels_detail: Some(channels_detail),
            tooltip,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::format_output_image_info;

    #[test]
    fn output_image_info_shows_channel_count_and_custom_names() {
        let opaque = format_output_image_info(
            (1024, 1024),
            Some((1024, 1024)),
            false,
            Some(12),
            false,
            &[],
        );
        assert_eq!(opaque.summary, "1024x1024 • 3 ch (RGB) • 12ms");
        assert_eq!(opaque.channels_detail, None);

        let transparent =
            format_output_image_info((512, 512), Some((1024, 1024)), true, Some(8), true, &[]);
        assert_eq!(
            transparent.summary,
            "Stale • 512x512 (full 1024x1024) • 4 ch (RGBA)"
        );
        assert_eq!(transparent.channels_detail, None);

        let one_custom = format_output_image_info(
            (1024, 1024),
            Some((1024, 1024)),
            false,
            Some(15),
            false,
            &["Alpha 1".to_string()],
        );
        assert_eq!(one_custom.summary, "1024x1024 • 4 ch • 15ms");
        assert_eq!(one_custom.channels_detail.as_deref(), Some("RGB + Alpha 1"));

        let multi_custom = format_output_image_info(
            (512, 512),
            Some((1024, 1024)),
            false,
            None,
            true,
            &["Roughness".to_string(), "Metallic".to_string()],
        );
        assert_eq!(multi_custom.summary, "512x512 (full 1024x1024) • 6 ch");
        assert_eq!(
            multi_custom.channels_detail.as_deref(),
            Some("RGBA + Roughness, Metallic")
        );
    }
}
