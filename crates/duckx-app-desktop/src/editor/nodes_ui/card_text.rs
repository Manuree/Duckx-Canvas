//! Node card bodies for [`NodeCategory::Text`] lightweight nodes.

use duckx_core::{
    DEFAULT_TEMPLATE_SLOTS, MAX_TEMPLATE_SLOTS, MAX_TEXT_DECIMALS, MAX_TEXT_PAD_WIDTH,
    MAX_TEXT_WRAP_WIDTH, ParseTextTarget, ScalarValue, SliceSplitMode, TextMatchOp,
    TextTransformOp, ToTextColorFormat, ToTextDataType, eval_to_text_color,
};

use super::*;

fn driven_text_preview(s: &str) -> String {
    let flat = s.replace("\r\n", " ↵ ").replace(['\n', '\r'], " ↵ ");
    if flat.chars().count() > 120 {
        let mut out: String = flat.chars().take(120).collect();
        out.push('…');
        out
    } else {
        flat
    }
}

fn effective_text_val(
    doc: &duckx_core::Document,
    obj_id: ObjectId,
    socket: SocketKey,
    fallback: &str,
) -> String {
    if let Some((from_object, from_socket)) = doc.effective_input(obj_id, socket)
        && let Some(val) = doc.eval_lightweight_output(from_object, from_socket)
    {
        let raw = match val {
            ScalarValue::Text(s) => s,
            other => other.format_compact(),
        };
        return driven_text_preview(&raw);
    }
    fallback.to_string()
}

fn effective_bool_val(
    doc: &duckx_core::Document,
    obj_id: ObjectId,
    socket: SocketKey,
    fallback: bool,
) -> bool {
    if let Some((from_object, from_socket)) = doc.effective_input(obj_id, socket)
        && let Some(val) = doc.eval_lightweight_output(from_object, from_socket)
    {
        return match val {
            ScalarValue::Bool(b) => b,
            ScalarValue::Number(n) => n.abs() > 1e-4,
            _ => fallback,
        };
    }
    fallback
}

fn effective_vec2_val(
    doc: &duckx_core::Document,
    obj_id: ObjectId,
    socket: SocketKey,
    fallback: [f32; 2],
) -> [f32; 2] {
    if let Some((from_object, from_socket)) = doc.effective_input(obj_id, socket)
        && let Some(val) = doc.eval_lightweight_output(from_object, from_socket)
        && let Some((vx, vy)) = val.as_vec2()
    {
        return [vx, vy];
    }
    fallback
}

fn effective_color_val(
    doc: &duckx_core::Document,
    obj_id: ObjectId,
    socket: SocketKey,
    fallback: [f32; 4],
) -> [f32; 4] {
    if let Some((from_object, from_socket)) = doc.effective_input(obj_id, socket)
        && let Some(c) = doc.eval_color_output(from_object, from_socket)
    {
        return [c.r, c.g, c.b, c.a];
    }
    fallback
}

fn compact_preview(s: &str) -> String {
    let trimmed = if s.chars().count() > 80 {
        let mut out: String = s.chars().take(80).collect();
        out.push('…');
        out
    } else {
        s.to_string()
    };
    if trimmed.is_empty() {
        "—".to_string()
    } else {
        trimmed.replace("\r\n", " ↵ ").replace(['\n', '\r'], " ↵ ")
    }
}

fn text_transform_dropdown_items() -> Vec<DropdownItem> {
    let mut items =
        Vec::with_capacity(TextTransformOp::ALL.len() + TextTransformOp::GROUPS.len() * 2);
    for (idx, (group, ops)) in TextTransformOp::GROUPS.iter().enumerate() {
        if idx > 0 {
            items.push(DropdownItem::separator());
        }
        items.push(DropdownItem::group(*group));
        for op in *ops {
            items.push(DropdownItem::option(op.as_str(), op.label()));
        }
    }
    items
}

impl Editor {
    pub(super) fn populate_text_node_card(
        &self,
        card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::Text { value } = params else {
            return card;
        };
        let v = view.clone();
        card.child(
            NodeField::string(SocketKey::TEXT.as_str(), value.clone())
                .label("Text")
                .placeholder("Enter text…")
                .on_change(move |next, _, cx| {
                    v.update(cx, |this, cx| {
                        this.set_node_params(obj_id, NodeParams::Text { value: next }, true, cx);
                    });
                }),
        )
    }

    pub(super) fn populate_to_text_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::ToText {
            data_type,
            number,
            bool_val,
            vec2,
            color,
            decimals,
            pad_width,
            color_format,
        } = *params
        else {
            return card;
        };

        let type_options: Vec<DropdownItem> = ToTextDataType::ALL
            .iter()
            .map(|t| DropdownItem::option(t.as_str(), t.label()))
            .collect();
        let v_ty = view.clone();
        card = card.child(
            NodeField::dropdown(
                "data_type",
                type_options,
                Some(SharedString::from(data_type.as_str())),
            )
            .label("Type")
            .on_select(move |val, _, cx| {
                if let Some(next_ty) = ToTextDataType::parse(val.as_ref()) {
                    v_ty.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::ToText {
                                data_type: next_ty,
                                number,
                                bool_val,
                                vec2,
                                color,
                                decimals,
                                pad_width,
                                color_format,
                            },
                            false,
                            cx,
                        );
                    });
                }
            }),
        );

        match data_type {
            ToTextDataType::Number => {
                let eff_n = effective_scalar_input(doc, obj_id, SocketKey::VALUE, number);
                let eff_dec =
                    effective_scalar_input(doc, obj_id, SocketKey::DECIMALS, decimals as f32);
                let vn = view.clone();
                let vd = view.clone();
                let vp = view.clone();
                card = card
                    .child(
                        NodeField::float(SocketKey::VALUE.as_str(), eff_n, -1_000_000.0..=1_000_000.0)
                            .label("Value")
                            .step(0.1)
                            .precision(2)
                            .on_change(move |next, _, cx| {
                                vn.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ToText {
                                            data_type,
                                            number: next,
                                            bool_val,
                                            vec2,
                                            color,
                                            decimals,
                                            pad_width,
                                            color_format,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(
                            SocketKey::DECIMALS.as_str(),
                            eff_dec,
                            -1.0..=MAX_TEXT_DECIMALS as f32,
                        )
                        .label("Decimals")
                        .step(1.0)
                        .precision(0)
                        .on_change(move |next, _, cx| {
                            vd.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ToText {
                                        data_type,
                                        number,
                                        bool_val,
                                        vec2,
                                        color,
                                        decimals: next.round().clamp(-1.0, MAX_TEXT_DECIMALS as f32)
                                            as i32,
                                        pad_width,
                                        color_format,
                                    },
                                    true,
                                    cx,
                                );
                            });
                        }),
                    )
                    .child(
                        NodeField::float("pad_width", pad_width as f32, 0.0..=MAX_TEXT_PAD_WIDTH as f32)
                            .label("Pad")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                vp.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ToText {
                                            data_type,
                                            number,
                                            bool_val,
                                            vec2,
                                            color,
                                            decimals,
                                            pad_width: next
                                                .round()
                                                .clamp(0.0, MAX_TEXT_PAD_WIDTH as f32)
                                                as u8,
                                            color_format,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            ToTextDataType::Bool => {
                let eff_b = effective_bool_val(doc, obj_id, SocketKey::VALUE, bool_val);
                let vb = view.clone();
                card = card.child(
                    NodeField::bool(SocketKey::VALUE.as_str(), eff_b)
                        .label("Value")
                        .on_change(move |next, _, cx| {
                            vb.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ToText {
                                        data_type,
                                        number,
                                        bool_val: next,
                                        vec2,
                                        color,
                                        decimals,
                                        pad_width,
                                        color_format,
                                    },
                                    false,
                                    cx,
                                );
                            });
                        }),
                );
            }
            ToTextDataType::Vec2 => {
                let eff_v = effective_vec2_val(doc, obj_id, SocketKey::VALUE, vec2);
                let eff_dec =
                    effective_scalar_input(doc, obj_id, SocketKey::DECIMALS, decimals as f32);
                let vv = view.clone();
                let vd = view.clone();
                card = card
                    .child(
                        NodeField::vec2(SocketKey::VALUE.as_str(), eff_v, -10_000.0..=10_000.0)
                            .label("Value")
                            .step(1.0)
                            .precision(2)
                            .on_change(move |next, _, cx| {
                                let x = next.first().copied().unwrap_or(0.0);
                                let y = next.get(1).copied().unwrap_or(0.0);
                                vv.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ToText {
                                            data_type,
                                            number,
                                            bool_val,
                                            vec2: [x, y],
                                            color,
                                            decimals,
                                            pad_width,
                                            color_format,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(
                            SocketKey::DECIMALS.as_str(),
                            eff_dec,
                            -1.0..=MAX_TEXT_DECIMALS as f32,
                        )
                        .label("Decimals")
                        .step(1.0)
                        .precision(0)
                        .on_change(move |next, _, cx| {
                            vd.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ToText {
                                        data_type,
                                        number,
                                        bool_val,
                                        vec2,
                                        color,
                                        decimals: next.round().clamp(-1.0, MAX_TEXT_DECIMALS as f32)
                                            as i32,
                                        pad_width,
                                        color_format,
                                    },
                                    true,
                                    cx,
                                );
                            });
                        }),
                    );
            }
            ToTextDataType::Color => {
                let c = effective_color_val(doc, obj_id, SocketKey::VALUE, color);
                let vc = view.clone();
                let vf = view.clone();
                let fmt_options: Vec<DropdownItem> = ToTextColorFormat::ALL
                    .iter()
                    .map(|f| DropdownItem::option(f.as_str(), f.label()))
                    .collect();
                card = card
                    .child(
                        NodeField::color(
                            SocketKey::VALUE.as_str(),
                            ui_color(duckx_core::Rgba::new(c[0], c[1], c[2], c[3])),
                        )
                        .label("Color")
                        .on_change(move |next, _, cx| {
                            let rgba = core_rgba(next);
                            vc.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ToText {
                                        data_type,
                                        number,
                                        bool_val,
                                        vec2,
                                        color: [rgba.r, rgba.g, rgba.b, rgba.a],
                                        decimals,
                                        pad_width,
                                        color_format,
                                    },
                                    false,
                                    cx,
                                );
                            });
                        }),
                    )
                    .child(
                        NodeField::dropdown(
                            "color_format",
                            fmt_options,
                            Some(SharedString::from(color_format.as_str())),
                        )
                        .label("Format")
                        .on_select(move |val, _, cx| {
                            if let Some(next_fmt) = ToTextColorFormat::parse(val.as_ref()) {
                                vf.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ToText {
                                            data_type,
                                            number,
                                            bool_val,
                                            vec2,
                                            color,
                                            decimals,
                                            pad_width,
                                            color_format: next_fmt,
                                        },
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    );
            }
        }

        let preview = doc
            .eval_lightweight_output(obj_id, SocketKey::TEXT)
            .map(|v| compact_preview(&v.format_compact()))
            .unwrap_or_else(|| "—".to_string());
        card.child(
            NodeField::display("out_text", preview)
                .label("Text")
                .socket_type(SocketTypeUi::Text),
        )
    }

    pub(super) fn populate_parse_text_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::ParseText {
            target,
            text,
            fallback_num,
            fallback_bool,
            fallback_color,
        } = params
        else {
            return card;
        };
        let target = *target;
        let fallback_num = *fallback_num;
        let fallback_bool = *fallback_bool;
        let fallback_color = *fallback_color;
        let text_owned = text.clone();

        let target_options: Vec<DropdownItem> = ParseTextTarget::ALL
            .iter()
            .map(|t| DropdownItem::option(t.as_str(), t.label()))
            .collect();
        let vt = view.clone();
        let t_for_ty = text_owned.clone();
        card = card.child(
            NodeField::dropdown(
                "target",
                target_options,
                Some(SharedString::from(target.as_str())),
            )
            .label("Target")
            .on_select(move |val, _, cx| {
                if let Some(next_target) = ParseTextTarget::parse(val.as_ref()) {
                    let t = t_for_ty.clone();
                    vt.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::ParseText {
                                target: next_target,
                                text: t,
                                fallback_num,
                                fallback_bool,
                                fallback_color,
                            },
                            false,
                            cx,
                        );
                    });
                }
            }),
        );

        let eff_text = effective_text_val(doc, obj_id, SocketKey::TEXT, text);
        let vs = view.clone();
        card = card.child(
            NodeField::string(SocketKey::TEXT.as_str(), eff_text)
                .label("Text")
                .placeholder("Value to parse…")
                .on_change(move |next, _, cx| {
                    vs.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::ParseText {
                                target,
                                text: next,
                                fallback_num,
                                fallback_bool,
                                fallback_color,
                            },
                            true,
                            cx,
                        );
                    });
                }),
        );

        let t_for_fb = text_owned;
        match target {
            ParseTextTarget::Number => {
                let eff_fb = effective_scalar_input(doc, obj_id, SocketKey::FALLBACK, fallback_num);
                let vf = view.clone();
                card = card.child(
                    NodeField::float(SocketKey::FALLBACK.as_str(), eff_fb, -1_000_000.0..=1_000_000.0)
                        .label("Fallback")
                        .step(0.1)
                        .precision(2)
                        .on_change(move |next, _, cx| {
                            let t = t_for_fb.clone();
                            vf.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ParseText {
                                        target,
                                        text: t,
                                        fallback_num: next,
                                        fallback_bool,
                                        fallback_color,
                                    },
                                    true,
                                    cx,
                                );
                            });
                        }),
                );
            }
            ParseTextTarget::Bool => {
                let eff_fb = effective_bool_val(doc, obj_id, SocketKey::FALLBACK, fallback_bool);
                let vf = view.clone();
                card = card.child(
                    NodeField::bool(SocketKey::FALLBACK.as_str(), eff_fb)
                        .label("Fallback")
                        .on_change(move |next, _, cx| {
                            let t = t_for_fb.clone();
                            vf.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ParseText {
                                        target,
                                        text: t,
                                        fallback_num,
                                        fallback_bool: next,
                                        fallback_color,
                                    },
                                    false,
                                    cx,
                                );
                            });
                        }),
                );
            }
            ParseTextTarget::Color => {
                let c = effective_color_val(doc, obj_id, SocketKey::FALLBACK, fallback_color);
                let vf = view.clone();
                card = card.child(
                    NodeField::color(
                        SocketKey::FALLBACK.as_str(),
                        ui_color(duckx_core::Rgba::new(c[0], c[1], c[2], c[3])),
                    )
                    .label("Fallback")
                    .on_change(move |next, _, cx| {
                        let rgba = core_rgba(next);
                        let t = t_for_fb.clone();
                        vf.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::ParseText {
                                    target,
                                    text: t,
                                    fallback_num,
                                    fallback_bool,
                                    fallback_color: [rgba.r, rgba.g, rgba.b, rgba.a],
                                },
                                false,
                                cx,
                            );
                        });
                    }),
                );
            }
        }

        let valid = doc
            .eval_lightweight_output(obj_id, SocketKey::VALID)
            .and_then(|v| match v {
                ScalarValue::Bool(b) => Some(b),
                _ => None,
            })
            .unwrap_or(false);
        let value_str = match target {
            ParseTextTarget::Color => doc
                .eval_color_output(obj_id, SocketKey::VALUE)
                .map(|c| eval_to_text_color([c.r, c.g, c.b, c.a], ToTextColorFormat::Hex))
                .unwrap_or_else(|| "—".to_string()),
            _ => scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::VALUE)),
        };

        card.child(
            NodeField::display("out_val", value_str)
                .label("Value")
                .socket_type(socket_type_to_ui(target.socket_type())),
        )
        .child(
            NodeField::display("out_valid", if valid { "true" } else { "false" })
                .label("Valid")
                .socket_type(SocketTypeUi::Bool),
        )
    }

    pub(super) fn populate_join_text_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::JoinText {
            delimiter,
            skip_empty,
        } = params
        else {
            return card;
        };
        let skip_empty = *skip_empty;
        let delim_owned = delimiter.clone();
        let eff_delim = effective_text_val(doc, obj_id, SocketKey::DELIMITER, delimiter);
        let wired_count = doc
            .connections_to(obj_id)
            .into_iter()
            .filter(|(_, conn)| conn.to_socket == SocketKey::TEXTS)
            .count();
        let preview = doc
            .eval_lightweight_output(obj_id, SocketKey::TEXT)
            .map(|v| compact_preview(&v.format_compact()))
            .unwrap_or_else(|| "—".to_string());

        let vd = view.clone();
        let vs = view.clone();
        card = card
            .child(
                NodeField::string(SocketKey::DELIMITER.as_str(), eff_delim)
                    .label("Delimiter")
                    .placeholder("space, comma…")
                    .on_change(move |next, _, cx| {
                        vd.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::JoinText {
                                    delimiter: next,
                                    skip_empty,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            )
            .child(
                NodeField::bool("skip_empty", skip_empty)
                    .label("Skip Empty")
                    .on_change(move |next, _, cx| {
                        let d = delim_owned.clone();
                        vs.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::JoinText {
                                    delimiter: d,
                                    skip_empty: next,
                                },
                                false,
                                cx,
                            );
                        });
                    }),
            )
            .child(
                NodeField::display("wired_count", format!("{wired_count} inputs"))
                    .label("Texts")
                    .socket_type(SocketTypeUi::Text),
            )
            .child(
                NodeField::display("out_text", preview)
                    .label("Result")
                    .socket_type(SocketTypeUi::Text),
            );
        card
    }

    pub(super) fn populate_text_template_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::TextTemplate {
            template,
            slot_count,
            slot_defaults,
        } = params
        else {
            return card;
        };
        let count = (*slot_count).clamp(1, MAX_TEMPLATE_SLOTS);
        let tpl_owned = template.clone();
        let mut defaults = slot_defaults.clone();
        defaults.resize(count, String::new());

        let eff_tpl = effective_text_val(doc, obj_id, SocketKey::TEMPLATE, template);
        let vt = view.clone();
        let defaults_for_tpl = defaults.clone();
        card = card.child(
            NodeField::string(SocketKey::TEMPLATE.as_str(), eff_tpl)
                .label("Template")
                .placeholder("{a} {b}")
                .on_change(move |next, _, cx| {
                    let defs = defaults_for_tpl.clone();
                    vt.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::TextTemplate {
                                template: next,
                                slot_count: count,
                                slot_defaults: defs,
                            },
                            true,
                            cx,
                        );
                    });
                }),
        );

        for (i, slot_key) in SocketKey::TEMPLATE_SLOTS[..count].iter().enumerate() {
            let eff_val = effective_text_val(doc, obj_id, *slot_key, &defaults[i]);
            let vs = view.clone();
            let tpl_for_slot = tpl_owned.clone();
            let defs_for_slot = defaults.clone();
            let field = NodeField::string(slot_key.as_str(), eff_val)
                .label(slot_key.display_label())
                .placeholder(format!("{{{}}}", slot_key.as_str()))
                .on_change(move |next, _, cx| {
                    let mut defs = defs_for_slot.clone();
                    if let Some(s) = defs.get_mut(i) {
                        *s = next;
                    }
                    let tpl = tpl_for_slot.clone();
                    vs.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::TextTemplate {
                                template: tpl,
                                slot_count: count,
                                slot_defaults: defs,
                            },
                            true,
                            cx,
                        );
                    });
                });
            card = card.child(field);
        }

        let va = view.clone();
        let vr = view.clone();
        let tpl_add = tpl_owned.clone();
        let defs_add = defaults.clone();
        let tpl_rem = tpl_owned;
        let defs_rem = defaults;
        card = card.child(
            NodeField::row("tpl-slot-actions")
                .child(
                    NodeField::button("tpl-add-slot", "Add Slot")
                        .icon("plus")
                        .disabled(count >= MAX_TEMPLATE_SLOTS)
                        .on_click(move |_, cx| {
                            let next_count = (count + 1).min(MAX_TEMPLATE_SLOTS);
                            let mut defs = defs_add.clone();
                            defs.resize(next_count, String::new());
                            let tpl = tpl_add.clone();
                            va.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::TextTemplate {
                                        template: tpl,
                                        slot_count: next_count,
                                        slot_defaults: defs,
                                    },
                                    false,
                                    cx,
                                );
                            });
                        }),
                )
                .fixed_child(
                    NodeField::button("tpl-rem-slot", "Remove")
                        .icon("minus")
                        .icon_only(true)
                        .fill_width(false)
                        .disabled(count <= 1.min(DEFAULT_TEMPLATE_SLOTS))
                        .tooltip("Remove last slot")
                        .on_click(move |_, cx| {
                            let next_count = count.saturating_sub(1).max(1);
                            let mut defs = defs_rem.clone();
                            defs.truncate(next_count);
                            let tpl = tpl_rem.clone();
                            vr.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::TextTemplate {
                                        template: tpl,
                                        slot_count: next_count,
                                        slot_defaults: defs,
                                    },
                                    false,
                                    cx,
                                );
                            });
                        }),
                ),
        );

        let preview = doc
            .eval_lightweight_output(obj_id, SocketKey::TEXT)
            .map(|v| compact_preview(&v.format_compact()))
            .unwrap_or_else(|| "—".to_string());
        card.child(
            NodeField::display("out_text", preview)
                .label("Result")
                .socket_type(SocketTypeUi::Text),
        )
    }

    pub(super) fn populate_replace_text_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::ReplaceText {
            text,
            find,
            replace,
            use_regex,
            case_sensitive,
            replace_all,
        } = params
        else {
            return card;
        };
        let (use_regex, case_sensitive, replace_all) =
            (*use_regex, *case_sensitive, *replace_all);
        let text_o = text.clone();
        let find_o = find.clone();
        let rep_o = replace.clone();

        let eff_text = effective_text_val(doc, obj_id, SocketKey::TEXT, text);
        let eff_find = effective_text_val(doc, obj_id, SocketKey::FIND, find);
        let eff_rep = effective_text_val(doc, obj_id, SocketKey::REPLACE, replace);

        let mk_base = |t: String, f: String, r: String, re: bool, cs: bool, all: bool| {
            NodeParams::ReplaceText {
                text: t,
                find: f,
                replace: r,
                use_regex: re,
                case_sensitive: cs,
                replace_all: all,
            }
        };

        let (vt, vf, vr) = (view.clone(), view.clone(), view.clone());
        let (t1, f1, r1) = (text_o.clone(), find_o.clone(), rep_o.clone());
        let (t2, f2, r2) = (text_o.clone(), find_o.clone(), rep_o.clone());
        let (t3, f3, r3) = (text_o.clone(), find_o.clone(), rep_o.clone());

        card = card
            .child(
                NodeField::string(SocketKey::TEXT.as_str(), eff_text)
                    .label("Text")
                    .placeholder("Input text…")
                    .on_change(move |next, _, cx| {
                        let p = mk_base(next, f1.clone(), r1.clone(), use_regex, case_sensitive, replace_all);
                        vt.update(cx, |this, cx| this.set_node_params(obj_id, p, true, cx));
                    }),
            )
            .child(
                NodeField::string(SocketKey::FIND.as_str(), eff_find)
                    .label("Find")
                    .placeholder("Search…")
                    .on_change(move |next, _, cx| {
                        let p = mk_base(t1.clone(), next, r2.clone(), use_regex, case_sensitive, replace_all);
                        vf.update(cx, |this, cx| this.set_node_params(obj_id, p, true, cx));
                    }),
            )
            .child(
                NodeField::string(SocketKey::REPLACE.as_str(), eff_rep)
                    .label("Replace")
                    .placeholder("Replacement…")
                    .on_change(move |next, _, cx| {
                        let p = mk_base(t2.clone(), f2.clone(), next, use_regex, case_sensitive, replace_all);
                        vr.update(cx, |this, cx| this.set_node_params(obj_id, p, true, cx));
                    }),
            );

        let (vre, vcs, vall) = (view.clone(), view.clone(), view.clone());
        let (t4, f4, r4) = (text_o.clone(), find_o.clone(), rep_o.clone());
        let (t5, f5, r5) = (text_o, find_o, rep_o);
        card = card
            .child(
                NodeField::bool("use_regex", use_regex)
                    .label("Regex")
                    .on_change(move |next, _, cx| {
                        let p = mk_base(t3.clone(), f3.clone(), r3.clone(), next, case_sensitive, replace_all);
                        vre.update(cx, |this, cx| this.set_node_params(obj_id, p, false, cx));
                    }),
            )
            .child(
                NodeField::bool("case_sensitive", case_sensitive)
                    .label("Case Sensitive")
                    .on_change(move |next, _, cx| {
                        let p = mk_base(t4.clone(), f4.clone(), r4.clone(), use_regex, next, replace_all);
                        vcs.update(cx, |this, cx| this.set_node_params(obj_id, p, false, cx));
                    }),
            )
            .child(
                NodeField::bool("replace_all", replace_all)
                    .label("Replace All")
                    .on_change(move |next, _, cx| {
                        let p = mk_base(
                            t5.clone(),
                            f5.clone(),
                            r5.clone(),
                            use_regex,
                            case_sensitive,
                            next,
                        );
                        vall.update(cx, |this, cx| this.set_node_params(obj_id, p, false, cx));
                    }),
            );

        let preview = doc
            .eval_lightweight_output(obj_id, SocketKey::TEXT)
            .map(|v| compact_preview(&v.format_compact()))
            .unwrap_or_else(|| "—".to_string());
        let count_str = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::COUNT));
        card.child(
            NodeField::display("out_text", preview)
                .label("Result")
                .socket_type(SocketTypeUi::Text),
        )
        .child(
            NodeField::display("out_count", count_str)
                .label("Count")
                .socket_type(SocketTypeUi::Number),
        )
    }

    pub(super) fn populate_text_transform_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::TextTransform { op, text, width } = params else {
            return card;
        };
        let (op, width) = (*op, *width);
        let text_o = text.clone();
        let eff_text = effective_text_val(doc, obj_id, SocketKey::TEXT, text);
        let v_op = view.clone();
        let v_t = view.clone();
        let t_for_op = text_o.clone();
        card = card
            .child(
                NodeField::dropdown(
                    "op",
                    text_transform_dropdown_items(),
                    Some(SharedString::from(op.as_str())),
                )
                .label("Op")
                .show_label(false)
                .searchable(true)
                .search_placeholder("Search transform…")
                .max_menu_height(px(320.0))
                .on_select(move |val, _, cx| {
                    if let Some(next_op) = TextTransformOp::parse(val.as_ref()) {
                        let t = t_for_op.clone();
                        v_op.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::TextTransform {
                                    op: next_op,
                                    text: t,
                                    width,
                                },
                                false,
                                cx,
                            );
                        });
                    }
                }),
            )
            .child(
                NodeField::string(SocketKey::TEXT.as_str(), eff_text)
                    .label("Text")
                    .placeholder("Input text…")
                    .on_change(move |next, _, cx| {
                        v_t.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::TextTransform {
                                    op,
                                    text: next,
                                    width,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );

        if op.uses_width() {
            let eff_w = effective_scalar_input(doc, obj_id, SocketKey::WIDTH, width as f32);
            let vw = view.clone();
            card = card.child(
                NodeField::float(SocketKey::WIDTH.as_str(), eff_w, 1.0..=MAX_TEXT_WRAP_WIDTH as f32)
                    .label("Width")
                    .step(1.0)
                    .precision(0)
                    .on_change(move |next, _, cx| {
                        let t = text_o.clone();
                        vw.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::TextTransform {
                                    op,
                                    text: t,
                                    width: next.round().clamp(1.0, MAX_TEXT_WRAP_WIDTH as f32)
                                        as u32,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );
        }

        let preview = doc
            .eval_lightweight_output(obj_id, SocketKey::TEXT)
            .map(|v| compact_preview(&v.format_compact()))
            .unwrap_or_else(|| "—".to_string());
        card.child(
            NodeField::display("out_text", preview)
                .label("Result")
                .socket_type(SocketTypeUi::Text),
        )
    }

    pub(super) fn populate_slice_split_text_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::SliceSplitText {
            mode,
            text,
            start,
            length,
            delimiter,
            index,
            pattern,
        } = params
        else {
            return card;
        };
        let (mode, start, length, index) = (*mode, *start, *length, *index);
        let text_o = text.clone();
        let delim_o = delimiter.clone();
        let pat_o = pattern.clone();

        let mode_options: Vec<DropdownItem> = SliceSplitMode::ALL
            .iter()
            .map(|m| DropdownItem::option(m.as_str(), m.label()))
            .collect();
        let vm = view.clone();
        let (t0, d0, p0) = (text_o.clone(), delim_o.clone(), pat_o.clone());
        card = card.child(
            NodeField::dropdown(
                "mode",
                mode_options,
                Some(SharedString::from(mode.as_str())),
            )
            .label("Mode")
            .on_select(move |val, _, cx| {
                if let Some(next_mode) = SliceSplitMode::parse(val.as_ref()) {
                    let (t, d, p) = (t0.clone(), d0.clone(), p0.clone());
                    vm.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::SliceSplitText {
                                mode: next_mode,
                                text: t,
                                start,
                                length,
                                delimiter: d,
                                index,
                                pattern: p,
                            },
                            false,
                            cx,
                        );
                    });
                }
            }),
        );

        let eff_text = effective_text_val(doc, obj_id, SocketKey::TEXT, text);
        let vt = view.clone();
        let (d1, p1) = (delim_o.clone(), pat_o.clone());
        card = card.child(
            NodeField::string(SocketKey::TEXT.as_str(), eff_text)
                .label("Text")
                .placeholder("Input text…")
                .on_change(move |next, _, cx| {
                    let (d, p) = (d1.clone(), p1.clone());
                    vt.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::SliceSplitText {
                                mode,
                                text: next,
                                start,
                                length,
                                delimiter: d,
                                index,
                                pattern: p,
                            },
                            true,
                            cx,
                        );
                    });
                }),
        );

        match mode {
            SliceSplitMode::Slice => {
                let eff_s = effective_scalar_input(doc, obj_id, SocketKey::START, start as f32);
                let eff_l = effective_scalar_input(doc, obj_id, SocketKey::LENGTH, length as f32);
                let (vs, vl) = (view.clone(), view.clone());
                let (t2, d2, p2) = (text_o.clone(), delim_o.clone(), pat_o.clone());
                card = card
                    .child(
                        NodeField::float(SocketKey::START.as_str(), eff_s, -10_000.0..=10_000.0)
                            .label("Start")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                let (t, d, p) = (t2.clone(), d2.clone(), p2.clone());
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::SliceSplitText {
                                            mode,
                                            text: t,
                                            start: next.round() as i32,
                                            length,
                                            delimiter: d,
                                            index,
                                            pattern: p,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::LENGTH.as_str(), eff_l, -1.0..=10_000.0)
                            .label("Length")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                let (t, d, p) = (text_o.clone(), delim_o.clone(), pat_o.clone());
                                vl.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::SliceSplitText {
                                            mode,
                                            text: t,
                                            start,
                                            length: next.round() as i32,
                                            delimiter: d,
                                            index,
                                            pattern: p,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            SliceSplitMode::SplitPick => {
                let eff_d = effective_text_val(doc, obj_id, SocketKey::DELIMITER, delimiter);
                let eff_i = effective_scalar_input(doc, obj_id, SocketKey::INDEX, index as f32);
                let (vd, vi) = (view.clone(), view.clone());
                let (t2, p2) = (text_o.clone(), pat_o.clone());
                card = card
                    .child(
                        NodeField::string(SocketKey::DELIMITER.as_str(), eff_d)
                            .label("Delimiter")
                            .placeholder(",")
                            .on_change(move |next, _, cx| {
                                let (t, p) = (t2.clone(), p2.clone());
                                vd.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::SliceSplitText {
                                            mode,
                                            text: t,
                                            start,
                                            length,
                                            delimiter: next,
                                            index,
                                            pattern: p,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::INDEX.as_str(), eff_i, -10_000.0..=10_000.0)
                            .label("Index")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                let (t, d, p) = (text_o.clone(), delim_o.clone(), pat_o.clone());
                                vi.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::SliceSplitText {
                                            mode,
                                            text: t,
                                            start,
                                            length,
                                            delimiter: d,
                                            index: next.round() as i32,
                                            pattern: p,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            SliceSplitMode::Line => {
                let eff_i = effective_scalar_input(doc, obj_id, SocketKey::INDEX, index as f32);
                let vi = view.clone();
                card = card.child(
                    NodeField::float(SocketKey::INDEX.as_str(), eff_i, -10_000.0..=10_000.0)
                        .label("Line Index")
                        .step(1.0)
                        .precision(0)
                        .on_change(move |next, _, cx| {
                            let (t, d, p) = (text_o.clone(), delim_o.clone(), pat_o.clone());
                            vi.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::SliceSplitText {
                                        mode,
                                        text: t,
                                        start,
                                        length,
                                        delimiter: d,
                                        index: next.round() as i32,
                                        pattern: p,
                                    },
                                    true,
                                    cx,
                                );
                            });
                        }),
                );
            }
            SliceSplitMode::RegexExtract => {
                let eff_p = effective_text_val(doc, obj_id, SocketKey::PATTERN, pattern);
                let eff_i = effective_scalar_input(doc, obj_id, SocketKey::INDEX, index as f32);
                let (vp, vi) = (view.clone(), view.clone());
                let (t2, d2) = (text_o.clone(), delim_o.clone());
                card = card
                    .child(
                        NodeField::string(SocketKey::PATTERN.as_str(), eff_p)
                            .label("Pattern")
                            .placeholder(r"(\d+)")
                            .on_change(move |next, _, cx| {
                                let (t, d) = (t2.clone(), d2.clone());
                                vp.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::SliceSplitText {
                                            mode,
                                            text: t,
                                            start,
                                            length,
                                            delimiter: d,
                                            index,
                                            pattern: next,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::INDEX.as_str(), eff_i, 0.0..=16.0)
                            .label("Group")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                let (t, d, p) = (text_o.clone(), delim_o.clone(), pat_o.clone());
                                vi.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::SliceSplitText {
                                            mode,
                                            text: t,
                                            start,
                                            length,
                                            delimiter: d,
                                            index: next.round().max(0.0) as i32,
                                            pattern: p,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
        }

        let preview = doc
            .eval_lightweight_output(obj_id, SocketKey::TEXT)
            .map(|v| compact_preview(&v.format_compact()))
            .unwrap_or_else(|| "—".to_string());
        let count_str = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::COUNT));
        let found_str = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::FOUND));
        card.child(
            NodeField::display("out_text", preview)
                .label("Text")
                .socket_type(SocketTypeUi::Text),
        )
        .child(
            NodeField::display("out_count", count_str)
                .label("Count")
                .socket_type(SocketTypeUi::Number),
        )
        .child(
            NodeField::display("out_found", found_str)
                .label("Found")
                .socket_type(SocketTypeUi::Bool),
        )
    }

    pub(super) fn populate_text_info_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::TextInfo { text } = params else {
            return card;
        };
        let eff_text = effective_text_val(doc, obj_id, SocketKey::TEXT, text);
        let vt = view.clone();
        card = card
            .child(
                NodeField::string(SocketKey::TEXT.as_str(), eff_text)
                    .label("Text")
                    .placeholder("Input text…")
                    .on_change(move |next, _, cx| {
                        vt.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::TextInfo { text: next },
                                true,
                                cx,
                            );
                        });
                    }),
            )
            .child(
                NodeField::display(
                    "out_chars",
                    scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::CHARS)),
                )
                .label("Chars")
                .socket_type(SocketTypeUi::Number),
            )
            .child(
                NodeField::display(
                    "out_words",
                    scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::WORDS)),
                )
                .label("Words")
                .socket_type(SocketTypeUi::Number),
            )
            .child(
                NodeField::display(
                    "out_lines",
                    scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::LINES)),
                )
                .label("Lines")
                .socket_type(SocketTypeUi::Number),
            )
            .child(
                NodeField::display(
                    "out_empty",
                    scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::EMPTY)),
                )
                .label("Empty")
                .socket_type(SocketTypeUi::Bool),
            );
        card
    }

    pub(super) fn populate_text_match_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::TextMatch {
            op,
            text,
            pattern,
            case_sensitive,
        } = params
        else {
            return card;
        };
        let (op, case_sensitive) = (*op, *case_sensitive);
        let text_o = text.clone();
        let pat_o = pattern.clone();

        let op_options: Vec<DropdownItem> = TextMatchOp::ALL
            .iter()
            .map(|o| DropdownItem::option(o.as_str(), o.label()))
            .collect();
        let vo = view.clone();
        let (t0, p0) = (text_o.clone(), pat_o.clone());
        card = card.child(
            NodeField::dropdown("op", op_options, Some(SharedString::from(op.as_str())))
                .label("Op")
                .on_select(move |val, _, cx| {
                    if let Some(next_op) = TextMatchOp::parse(val.as_ref()) {
                        let (t, p) = (t0.clone(), p0.clone());
                        vo.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::TextMatch {
                                    op: next_op,
                                    text: t,
                                    pattern: p,
                                    case_sensitive,
                                },
                                false,
                                cx,
                            );
                        });
                    }
                }),
        );

        let eff_text = effective_text_val(doc, obj_id, SocketKey::TEXT, text);
        let vt = view.clone();
        let p1 = pat_o.clone();
        card = card.child(
            NodeField::string(SocketKey::TEXT.as_str(), eff_text)
                .label("Text")
                .placeholder("Input text…")
                .on_change(move |next, _, cx| {
                    let p = p1.clone();
                    vt.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::TextMatch {
                                op,
                                text: next,
                                pattern: p,
                                case_sensitive,
                            },
                            true,
                            cx,
                        );
                    });
                }),
        );

        if op.uses_pattern() {
            let eff_pat = effective_text_val(doc, obj_id, SocketKey::PATTERN, pattern);
            let vp = view.clone();
            let vc = view.clone();
            let t2 = text_o.clone();
            card = card
                .child(
                    NodeField::string(SocketKey::PATTERN.as_str(), eff_pat)
                        .label("Pattern")
                        .placeholder("Search…")
                        .on_change(move |next, _, cx| {
                            let t = t2.clone();
                            vp.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::TextMatch {
                                        op,
                                        text: t,
                                        pattern: next,
                                        case_sensitive,
                                    },
                                    true,
                                    cx,
                                );
                            });
                        }),
                )
                .child(
                    NodeField::bool("case_sensitive", case_sensitive)
                        .label("Case Sensitive")
                        .on_change(move |next, _, cx| {
                            let (t, p) = (text_o.clone(), pat_o.clone());
                            vc.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::TextMatch {
                                        op,
                                        text: t,
                                        pattern: p,
                                        case_sensitive: next,
                                    },
                                    false,
                                    cx,
                                );
                            });
                        }),
                );
        }

        card.child(
            NodeField::display(
                "out_res",
                scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::RESULT)),
            )
            .label("Result")
            .socket_type(SocketTypeUi::Bool),
        )
        .child(
            NodeField::display(
                "out_idx",
                scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::INDEX)),
            )
            .label("Index")
            .socket_type(SocketTypeUi::Number),
        )
        .child(
            NodeField::display(
                "out_cnt",
                scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::COUNT)),
            )
            .label("Count")
            .socket_type(SocketTypeUi::Number),
        )
    }

    pub(super) fn populate_text_to_image_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::TextToImage(stored) = params else {
            return card;
        };
        let resolved = doc.resolve_text_to_image(obj_id, stored);
        let target_w =
            (resolved.width >= duckx_core::MIN_TEXT_IMAGE_DIM).then_some(resolved.width);
        let artboard_opt = doc.connected_ascii_artboard_for_text_to_image(obj_id);
        let (est_w, est_h) = if let Some((_, ref ascii)) = artboard_opt {
            duckx_core::ascii_artboard_image_dims(ascii, resolved.padding, target_w)
        } else {
            resolved.estimated_dims()
        };
        let stored_base = stored.clone();

        let update_tti = move |view: &gpui::Entity<Editor>,
                               base: &duckx_core::TextToImageParams,
                               coalesce: bool,
                               mutate: &dyn Fn(&mut duckx_core::TextToImageParams),
                               cx: &mut gpui::App| {
            let mut next = base.clone();
            mutate(&mut next);
            next.sanitize();
            view.update(cx, |this, cx| {
                this.set_node_params(obj_id, NodeParams::TextToImage(next), coalesce, cx);
            });
        };

        if let Some((_, ascii)) = artboard_opt {
            let vc = view.clone();
            let bc = stored_base.clone();
            let vbg = view.clone();
            let bbg = stored_base.clone();
            let vw = view.clone();
            let bw = stored_base.clone();
            let vp = view.clone();
            let bp = stored_base.clone();
            let vr = view.clone();
            let br = stored_base;
            return card
                .child(
                    NodeField::display(
                        SocketKey::ARTBOARD.as_str(),
                        format!("{} × {} grid", ascii.grid_width, ascii.grid_height),
                    )
                    .label("Artboard")
                    .socket_type(SocketTypeUi::Object),
                )
                .child(
                    NodeField::color(
                        SocketKey::COLOR.as_str(),
                        ui_color(duckx_core::Rgba::new(
                            resolved.color[0],
                            resolved.color[1],
                            resolved.color[2],
                            resolved.color[3],
                        )),
                    )
                    .label("Color")
                    .on_change(move |next, _, cx| {
                        let c = core_rgba(next);
                        update_tti(&vc, &bc, false, &|p| p.color = [c.r, c.g, c.b, c.a], cx);
                    }),
                )
                .child(
                    NodeField::color(
                        SocketKey::BACKGROUND.as_str(),
                        ui_color(duckx_core::Rgba::new(
                            resolved.bg_color[0],
                            resolved.bg_color[1],
                            resolved.bg_color[2],
                            resolved.bg_color[3],
                        )),
                    )
                    .label("Background")
                    .on_change(move |next, _, cx| {
                        let c = core_rgba(next);
                        update_tti(&vbg, &bbg, false, &|p| p.bg_color = [c.r, c.g, c.b, c.a], cx);
                    }),
                )
                .child(
                    NodeField::float(
                        SocketKey::WIDTH.as_str(),
                        resolved.width as f32,
                        0.0..=duckx_core::MAX_TEXT_IMAGE_DIM as f32,
                    )
                    .label("Width (0=Auto)")
                    .step(1.0)
                    .precision(0)
                    .on_change(move |next, _, cx| {
                        let w = next.round().max(0.0) as u32;
                        update_tti(&vw, &bw, true, &|p| p.width = w, cx);
                    }),
                )
                .child(
                    NodeField::float(
                        "padding",
                        resolved.padding as f32,
                        0.0..=duckx_core::MAX_TEXT_IMAGE_PADDING as f32,
                    )
                    .label("Padding")
                    .step(1.0)
                    .precision(0)
                    .on_change(move |next, _, cx| {
                        update_tti(&vp, &bp, true, &|p| p.padding = next.round().max(0.0) as u32, cx);
                    }),
                )
                .child(
                    NodeField::float(
                        "corner_radius",
                        resolved.corner_radius as f32,
                        0.0..=duckx_core::MAX_TEXT_IMAGE_RADIUS as f32,
                    )
                    .label("Radius")
                    .step(1.0)
                    .precision(0)
                    .on_change(move |next, _, cx| {
                        update_tti(
                            &vr,
                            &br,
                            true,
                            &|p| p.corner_radius = next.round().max(0.0) as u32,
                            cx,
                        );
                    }),
                )
                .child(
                    NodeField::display("out_size", format!("{est_w} × {est_h} px"))
                        .label("Output")
                        .socket_type(SocketTypeUi::Image),
                );
        }

        if let Some((src_id, opts)) = doc.connected_image_to_ascii_for_text_to_image(obj_id) {
            let live_grid = self
                .nodes
                .sinks
                .get(&src_id)
                .and_then(|s| s.ascii_output.as_ref());
            let (source_label, out_label) = if let Some(out) = live_grid {
                let (w, h) = duckx_core::ascii_grid_image_dims(
                    out.width,
                    out.height,
                    duckx_core::AsciiArtboard::DEFAULT_CELL_W,
                    duckx_core::AsciiArtboard::DEFAULT_CELL_H,
                    resolved.padding,
                    target_w,
                );
                (
                    format!("Image to ASCII · {} × {} grid", out.width, out.height),
                    format!("{w} × {h} px"),
                )
            } else if let (Some(w), Some(h)) = (
                doc.eval_lightweight_output(obj_id, SocketKey::WIDTH)
                    .and_then(|v| v.as_number())
                    .map(|n| n.round() as u32),
                doc.eval_lightweight_output(obj_id, SocketKey::HEIGHT)
                    .and_then(|v| v.as_number())
                    .map(|n| n.round() as u32),
            ) {
                (
                    format!("Image to ASCII · {} cols", opts.width),
                    format!("{w} × {h} px"),
                )
            } else {
                (
                    format!("Image to ASCII · {} cols · connect image", opts.width),
                    "—".to_string(),
                )
            };

            let vc = view.clone();
            let bc = stored_base.clone();
            let vbg = view.clone();
            let bbg = stored_base.clone();
            let vw = view.clone();
            let bw = stored_base.clone();
            let vp = view.clone();
            let bp = stored_base.clone();
            let vr = view.clone();
            let br = stored_base;
            return card
                .child(
                    NodeField::display(SocketKey::TEXT.as_str(), source_label)
                        .label("Source")
                        .socket_type(SocketTypeUi::Text),
                )
                .child(
                    NodeField::color(
                        SocketKey::COLOR.as_str(),
                        ui_color(duckx_core::Rgba::new(
                            resolved.color[0],
                            resolved.color[1],
                            resolved.color[2],
                            resolved.color[3],
                        )),
                    )
                    .label("Color")
                    .on_change(move |next, _, cx| {
                        let c = core_rgba(next);
                        update_tti(&vc, &bc, false, &|p| p.color = [c.r, c.g, c.b, c.a], cx);
                    }),
                )
                .child(
                    NodeField::color(
                        SocketKey::BACKGROUND.as_str(),
                        ui_color(duckx_core::Rgba::new(
                            resolved.bg_color[0],
                            resolved.bg_color[1],
                            resolved.bg_color[2],
                            resolved.bg_color[3],
                        )),
                    )
                    .label("Background")
                    .on_change(move |next, _, cx| {
                        let c = core_rgba(next);
                        update_tti(&vbg, &bbg, false, &|p| p.bg_color = [c.r, c.g, c.b, c.a], cx);
                    }),
                )
                .child(
                    NodeField::float(
                        SocketKey::WIDTH.as_str(),
                        resolved.width as f32,
                        0.0..=duckx_core::MAX_TEXT_IMAGE_DIM as f32,
                    )
                    .label("Width (0=Auto)")
                    .step(1.0)
                    .precision(0)
                    .on_change(move |next, _, cx| {
                        let w = next.round().max(0.0) as u32;
                        update_tti(&vw, &bw, true, &|p| p.width = w, cx);
                    }),
                )
                .child(
                    NodeField::float(
                        "padding",
                        resolved.padding as f32,
                        0.0..=duckx_core::MAX_TEXT_IMAGE_PADDING as f32,
                    )
                    .label("Padding")
                    .step(1.0)
                    .precision(0)
                    .on_change(move |next, _, cx| {
                        update_tti(&vp, &bp, true, &|p| p.padding = next.round().max(0.0) as u32, cx);
                    }),
                )
                .child(
                    NodeField::float(
                        "corner_radius",
                        resolved.corner_radius as f32,
                        0.0..=duckx_core::MAX_TEXT_IMAGE_RADIUS as f32,
                    )
                    .label("Radius")
                    .step(1.0)
                    .precision(0)
                    .on_change(move |next, _, cx| {
                        update_tti(
                            &vr,
                            &br,
                            true,
                            &|p| p.corner_radius = next.round().max(0.0) as u32,
                            cx,
                        );
                    }),
                )
                .child(
                    NodeField::display("out_size", out_label)
                        .label("Output")
                        .socket_type(SocketTypeUi::Image),
                );
        }

        let vt = view.clone();
        let bt = stored_base.clone();
        let display_text = effective_text_val(doc, obj_id, SocketKey::TEXT, &stored.text);
        card = card.child(
            NodeField::string(SocketKey::TEXT.as_str(), display_text)
                .label("Text")
                .placeholder("Text to render…")
                .on_change(move |next, _, cx| {
                    update_tti(&vt, &bt, true, &|p| p.text = next.clone(), cx);
                }),
        );

        let vf = view.clone();
        let bf = stored_base.clone();
        card = card.child(
            NodeField::string("font_family", resolved.font_family.clone())
                .label("Font")
                .placeholder("Google Sans")
                .on_change(move |next, _, cx| {
                    update_tti(&vf, &bf, true, &|p| p.font_family = next.clone(), cx);
                }),
        );

        let vs = view.clone();
        let bs = stored_base.clone();
        card = card.child(
            NodeField::float(
                SocketKey::SIZE.as_str(),
                resolved.font_size,
                duckx_core::MIN_TEXT_IMAGE_SIZE..=duckx_core::MAX_TEXT_IMAGE_SIZE,
            )
            .label("Size")
            .step(1.0)
            .precision(0)
            .on_change(move |next, _, cx| {
                update_tti(&vs, &bs, true, &|p| p.font_size = next, cx);
            }),
        );

        let weights: Vec<DropdownItem> = [
            ("300", "Light (300)"),
            ("400", "Regular (400)"),
            ("500", "Medium (500)"),
            ("600", "SemiBold (600)"),
            ("700", "Bold (700)"),
            ("800", "ExtraBold (800)"),
        ]
        .into_iter()
        .map(|(v, l)| DropdownItem::option(v, l))
        .collect();
        let cur_w = resolved.font_weight.to_string();
        let vw_drop = view.clone();
        let bw_drop = stored_base.clone();
        let vi = view.clone();
        let bi = stored_base.clone();
        card = card
            .child(
                NodeField::dropdown("font_weight", weights, Some(SharedString::from(cur_w)))
                    .label("Weight")
                    .on_select(move |val, _, cx| {
                        if let Ok(w) = val.parse::<u16>() {
                            update_tti(&vw_drop, &bw_drop, false, &|p| p.font_weight = w, cx);
                        }
                    }),
            )
            .child(
                NodeField::bool("italic", resolved.italic)
                    .label("Italic")
                    .on_change(move |next, _, cx| {
                        update_tti(&vi, &bi, false, &|p| p.italic = next, cx);
                    }),
            );

        let align_idx = match resolved.align {
            duckx_core::TextAlign::Left => 0,
            duckx_core::TextAlign::Center => 1,
            duckx_core::TextAlign::Right => 2,
            duckx_core::TextAlign::Justify => 3,
        };
        let va = view.clone();
        let ba = stored_base.clone();
        card = card.child(
            NodeField::segmented(
                "align",
                vec![
                    SegmentedOption::new("L"),
                    SegmentedOption::new("C"),
                    SegmentedOption::new("R"),
                    SegmentedOption::new("J"),
                ],
                align_idx,
            )
            .label("Align")
            .on_select(move |idx, _, cx| {
                let align = match idx {
                    1 => duckx_core::TextAlign::Center,
                    2 => duckx_core::TextAlign::Right,
                    3 => duckx_core::TextAlign::Justify,
                    _ => duckx_core::TextAlign::Left,
                };
                update_tti(&va, &ba, false, &|p| p.align = align, cx);
            }),
        );

        let vlh = view.clone();
        let blh = stored_base.clone();
        let vc = view.clone();
        let bc = stored_base.clone();
        let vbg = view.clone();
        let bbg = stored_base.clone();
        card = card
            .child(
                NodeField::float("line_height", resolved.line_height, 0.8..=3.0)
                    .label("Line H")
                    .step(0.05)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        update_tti(&vlh, &blh, true, &|p| p.line_height = next, cx);
                    }),
            )
            .child(
                NodeField::color(
                    SocketKey::COLOR.as_str(),
                    ui_color(duckx_core::Rgba::new(
                        resolved.color[0],
                        resolved.color[1],
                        resolved.color[2],
                        resolved.color[3],
                    )),
                )
                .label("Color")
                .on_change(move |next, _, cx| {
                    let c = core_rgba(next);
                    update_tti(&vc, &bc, false, &|p| p.color = [c.r, c.g, c.b, c.a], cx);
                }),
            )
            .child(
                NodeField::color(
                    SocketKey::BACKGROUND.as_str(),
                    ui_color(duckx_core::Rgba::new(
                        resolved.bg_color[0],
                        resolved.bg_color[1],
                        resolved.bg_color[2],
                        resolved.bg_color[3],
                    )),
                )
                .label("Background")
                .on_change(move |next, _, cx| {
                    let c = core_rgba(next);
                    update_tti(&vbg, &bbg, false, &|p| p.bg_color = [c.r, c.g, c.b, c.a], cx);
                }),
            );

        let vw = view.clone();
        let bw = stored_base.clone();
        let vh = view.clone();
        let bh = stored_base.clone();
        let vp = view.clone();
        let bp = stored_base.clone();
        let vr = view.clone();
        let br = stored_base;
        card.child(
            NodeField::float(
                SocketKey::WIDTH.as_str(),
                resolved.width as f32,
                0.0..=duckx_core::MAX_TEXT_IMAGE_DIM as f32,
            )
            .label("Width (0=Auto)")
            .step(1.0)
            .precision(0)
            .on_change(move |next, _, cx| {
                let w = next.round().max(0.0) as u32;
                update_tti(&vw, &bw, true, &|p| p.width = w, cx);
            }),
        )
        .child(
            NodeField::float(
                SocketKey::HEIGHT.as_str(),
                resolved.height as f32,
                0.0..=duckx_core::MAX_TEXT_IMAGE_DIM as f32,
            )
            .label("Height (0=Auto)")
            .step(1.0)
            .precision(0)
            .on_change(move |next, _, cx| {
                let h = next.round().max(0.0) as u32;
                update_tti(&vh, &bh, true, &|p| p.height = h, cx);
            }),
        )
        .child(
            NodeField::float(
                "padding",
                resolved.padding as f32,
                0.0..=duckx_core::MAX_TEXT_IMAGE_PADDING as f32,
            )
            .label("Padding")
            .step(1.0)
            .precision(0)
            .on_change(move |next, _, cx| {
                update_tti(&vp, &bp, true, &|p| p.padding = next.round().max(0.0) as u32, cx);
            }),
        )
        .child(
            NodeField::float(
                "corner_radius",
                resolved.corner_radius as f32,
                0.0..=duckx_core::MAX_TEXT_IMAGE_RADIUS as f32,
            )
            .label("Radius")
            .step(1.0)
            .precision(0)
            .on_change(move |next, _, cx| {
                update_tti(
                    &vr,
                    &br,
                    true,
                    &|p| p.corner_radius = next.round().max(0.0) as u32,
                    cx,
                );
            }),
        )
        .child(
            NodeField::display("out_size", format!("{est_w} × {est_h} px"))
                .label("Output")
                .socket_type(SocketTypeUi::Image),
        )
    }

    pub(super) fn populate_image_to_text_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::ImageToText(ocr) = params else {
            return card;
        };
        let ocr = ocr.clone();
        let has_image = doc.effective_input(obj_id, SocketKey::IMAGE).is_some();
        let is_running = self.ocr_nodes.is_running(obj_id);

        let engine_opts: Vec<DropdownItem> = duckx_core::OcrNodeEngine::ALL
            .iter()
            .map(|e| DropdownItem::option(e.as_str(), e.label()))
            .collect();
        let ve = view.clone();
        let ocr_e = ocr.clone();
        card = card.child(
            NodeField::dropdown(
                "ocr_engine",
                engine_opts,
                Some(SharedString::from(ocr.engine.as_str())),
            )
            .label("Engine")
            .on_select(move |val, _, cx| {
                if let Some(next_engine) = duckx_core::OcrNodeEngine::parse(val.as_ref()) {
                    let mut next = ocr_e.clone();
                    next.engine = next_engine;
                    ve.update(cx, |this, cx| {
                        this.set_node_params(obj_id, NodeParams::ImageToText(next), false, cx);
                    });
                }
            }),
        );

        let mode_idx = match ocr.output_mode {
            duckx_core::OcrNodeOutputMode::Plain => 0,
            duckx_core::OcrNodeOutputMode::Markdown => 1,
        };
        let vm = view.clone();
        let ocr_m = ocr.clone();
        card = card.child(
            NodeField::segmented(
                "ocr_mode",
                vec![SegmentedOption::new("Plain"), SegmentedOption::new("Markdown")],
                mode_idx,
            )
            .label("Mode")
            .on_select(move |idx, _, cx| {
                let mut next = ocr_m.clone();
                next.output_mode = if idx == 1 {
                    duckx_core::OcrNodeOutputMode::Markdown
                } else {
                    duckx_core::OcrNodeOutputMode::Plain
                };
                vm.update(cx, |this, cx| {
                    this.set_node_params(obj_id, NodeParams::ImageToText(next), false, cx);
                });
            }),
        );

        if is_running {
            let vc = view.clone();
            card = card.child(
                NodeField::button("ocr-cancel", "Cancel OCR")
                    .icon("x")
                    .on_click(move |_, cx| {
                        vc.update(cx, |this, cx| this.cancel_ocr_node(obj_id, cx));
                    }),
            );
            if let Some(status) = self.ocr_nodes.status_for(obj_id) {
                card = card.child(
                    NodeField::display("ocr-status", status.to_string()).show_label(false),
                );
            }
        } else {
            let vr = view.clone();
            card = card.child(
                NodeField::button("ocr-run", "Run OCR")
                    .icon("text-recognition")
                    .disabled(!has_image)
                    .tooltip(if has_image {
                        "Extract text from the connected image"
                    } else {
                        "Connect an image source first"
                    })
                    .on_click(move |window, cx| {
                        vr.update(cx, |this, cx| this.run_ocr_node(obj_id, window, cx));
                    }),
            );
        }

        if let Some(err) = self.ocr_nodes.error_for(obj_id) {
            card = card.child(
                NodeField::display("ocr-error", compact_preview(err)).label("Error"),
            );
        }

        card.child(
            NodeField::display("ocr-out", compact_preview(&ocr.last_text))
                .label("Text")
                .socket_type(SocketTypeUi::Text),
        )
    }
}
