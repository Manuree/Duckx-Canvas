use super::*;

fn effective_bool_input(
    doc: &duckx_core::Document,
    obj_id: ObjectId,
    socket: SocketKey,
    fallback: bool,
) -> bool {
    if let Some((from_object, from_socket)) = doc.effective_input(obj_id, socket)
        && let Some(val) = doc.eval_lightweight_output(from_object, from_socket)
    {
        return match val {
            duckx_core::ScalarValue::Bool(b) => b,
            duckx_core::ScalarValue::Number(n) => n.abs() > 1e-4,
            _ => fallback,
        };
    }
    fallback
}

fn effective_vec2_input(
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

fn effective_color_input(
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

fn effective_text_input(
    doc: &duckx_core::Document,
    obj_id: ObjectId,
    socket: SocketKey,
    fallback: &str,
) -> String {
    let flatten = |s: &str| {
        let flat = s.replace("\r\n", " ↵ ").replace(['\n', '\r'], " ↵ ");
        if flat.chars().count() > 120 {
            let mut out: String = flat.chars().take(120).collect();
            out.push('…');
            out
        } else {
            flat
        }
    };
    if let Some((from_object, from_socket)) = doc.effective_input(obj_id, socket) {
        if let Some(Payload::Text(text)) = doc.object_payload(from_object)
            && from_socket == SocketKey::TEXT
        {
            return flatten(text.content.as_ref());
        }
        if let Some(val) = doc.eval_lightweight_output(from_object, from_socket) {
            return flatten(&val.format_compact());
        }
    }
    fallback.to_string()
}

#[allow(clippy::too_many_arguments)]
fn port_value_field(
    key: &'static str,
    label: &'static str,
    data_type: SocketType,
    value: &GroupPortValue,
    driven: bool,
    active: bool,
    obj_id: ObjectId,
    doc: &duckx_core::Document,
    is_true: bool,
    condition: bool,
    other_value: &GroupPortValue,
    view: &gpui::Entity<Editor>,
) -> gpui_duckx::NodeItem {
    let other_value = other_value.clone();
    let v = view.clone();
    let build_params = move |next_val: GroupPortValue| -> NodeParams {
        if is_true {
            NodeParams::IfElse {
                data_type,
                condition,
                true_value: next_val,
                false_value: other_value.clone(),
            }
        } else {
            NodeParams::IfElse {
                data_type,
                condition,
                true_value: other_value.clone(),
                false_value: next_val,
            }
        }
    };
    let sock = if is_true {
        SocketKey::TRUE
    } else {
        SocketKey::FALSE
    };
    match data_type {
        SocketType::Number => {
            let fallback = match value {
                GroupPortValue::Number(n) => *n,
                _ => 0.0,
            };
            let val = effective_scalar_input(doc, obj_id, sock, fallback);
            NodeField::float(key, val, -10_000.0..=10_000.0)
                .label(label)
                .step(0.1)
                .precision(2)
                .on_change(move |next, _, cx| {
                    let params = build_params(GroupPortValue::Number(next));
                    v.update(cx, |this, cx| {
                        this.set_node_params(obj_id, params, true, cx);
                    });
                })
                .into()
        }
        SocketType::Bool => {
            let fallback = matches!(value, GroupPortValue::Bool(true));
            let val = effective_bool_input(doc, obj_id, sock, fallback);
            NodeField::bool(key, val)
                .label(label)
                .on_change(move |next, _, cx| {
                    let params = build_params(GroupPortValue::Bool(next));
                    v.update(cx, |this, cx| {
                        this.set_node_params(obj_id, params, false, cx);
                    });
                })
                .into()
        }
        SocketType::Text => {
            let fallback = match value {
                GroupPortValue::Text(s) => s.as_str(),
                _ => "",
            };
            let val = effective_text_input(doc, obj_id, sock, fallback);
            NodeField::string(key, val)
                .label(label)
                .on_change(move |next, _, cx| {
                    let params = build_params(GroupPortValue::Text(next));
                    v.update(cx, |this, cx| {
                        this.set_node_params(obj_id, params, true, cx);
                    });
                })
                .into()
        }
        SocketType::Color => {
            let fallback = match *value {
                GroupPortValue::Color(rgba) => rgba,
                _ => [1.0, 1.0, 1.0, 1.0],
            };
            let c = effective_color_input(doc, obj_id, sock, fallback);
            NodeField::color(key, ui_color(duckx_core::Rgba::new(c[0], c[1], c[2], c[3])))
                .label(label)
                .on_change(move |next, _, cx| {
                    let rgba = core_rgba(next);
                    let params =
                        build_params(GroupPortValue::Color([rgba.r, rgba.g, rgba.b, rgba.a]));
                    v.update(cx, |this, cx| {
                        this.set_node_params(obj_id, params, false, cx);
                    });
                })
                .into()
        }
        SocketType::Vec2 => {
            let fallback = match *value {
                GroupPortValue::Vec2(vec) => vec,
                _ => [0.0, 0.0],
            };
            let vec = effective_vec2_input(doc, obj_id, sock, fallback);
            NodeField::vec2(key, vec, -10_000.0..=10_000.0)
                .label(label)
                .step(1.0)
                .precision(2)
                .on_change(move |next, _, cx| {
                    let x = next.first().copied().unwrap_or(0.0);
                    let y = next.get(1).copied().unwrap_or(0.0);
                    let params = build_params(GroupPortValue::Vec2([x, y]));
                    v.update(cx, |this, cx| {
                        this.set_node_params(obj_id, params, true, cx);
                    });
                })
                .into()
        }
        SocketType::Image
        | SocketType::Path
        | SocketType::Style
        | SocketType::Object
        | SocketType::Handle
        | SocketType::Any => {
            let status = match (driven, active) {
                (true, true) => "Connected · Active",
                (true, false) => "Connected · Skipped",
                (false, true) => "Unwired · Active",
                (false, false) => "Unwired",
            };
            NodeField::display(key, status)
                .label(label)
                .socket_type(socket_type_to_ui(data_type))
                .into()
        }
    }
}

impl Editor {
    pub(super) fn populate_boolean_card(
        &self,
        card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::Boolean { value } = *params else {
            return card;
        };
        let v = view.clone();
        card.child(
            NodeField::bool(SocketKey::VALUE.as_str(), value)
                .label("Value")
                .on_change(move |next, _, cx| {
                    v.update(cx, |this, cx| {
                        this.set_node_params(obj_id, NodeParams::Boolean { value: next }, false, cx);
                    });
                }),
        )
    }

    pub(super) fn populate_logic_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::Logic { op, a, b } = *params else {
            return card;
        };
        let eff_a = effective_bool_input(doc, obj_id, SocketKey::A, a);
        let eff_b = effective_bool_input(doc, obj_id, SocketKey::B, b);
        let evaluated = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::RESULT));
        let op_options: Vec<DropdownOption> = LogicOp::ALL
            .iter()
            .map(|m| DropdownOption::new(m.as_str(), m.label()))
            .collect();
        let vo = view.clone();
        let va = view.clone();
        let vb = view.clone();
        card = card
            .child(
                NodeField::dropdown_options(
                    "op",
                    op_options,
                    Some(SharedString::from(op.as_str())),
                )
                .label("Op")
                .show_label(false)
                .searchable(true)
                .search_placeholder("Search boolean op…")
                .on_select(move |val, _, cx| {
                    if let Some(next_op) = LogicOp::parse(val.as_ref()) {
                        vo.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::Logic {
                                    op: next_op,
                                    a,
                                    b,
                                },
                                false,
                                cx,
                            );
                        });
                    }
                }),
            )
            .child(
                NodeField::bool(SocketKey::A.as_str(), eff_a)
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
            );
        if op.arity() >= 2 {
            card = card.child(
                NodeField::bool(SocketKey::B.as_str(), eff_b)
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
            );
        }
        card.child(
            NodeField::display("result", evaluated)
                .label("Out")
                .socket_type(SocketTypeUi::Bool),
        )
    }

    pub(super) fn populate_compare_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::Compare {
            data_type,
            op,
            vec_mode,
            epsilon,
            a_num,
            b_num,
            a_vec,
            b_vec,
            a_color,
            b_color,
            ref a_text,
            ref b_text,
        } = *params
        else {
            return card;
        };
        let a_text = a_text.clone();
        let b_text = b_text.clone();
        let evaluated = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::RESULT));

        let base_params = NodeParams::Compare {
            data_type,
            op,
            vec_mode,
            epsilon,
            a_num,
            b_num,
            a_vec,
            b_vec,
            a_color,
            b_color,
            a_text: a_text.clone(),
            b_text: b_text.clone(),
        };

        let ty_options: Vec<DropdownOption> = CompareDataType::ALL
            .iter()
            .map(|t| DropdownOption::new(t.as_str(), t.label()))
            .collect();
        let op_options: Vec<DropdownOption> = CompareOp::ALL
            .iter()
            .map(|o| DropdownOption::new(o.as_str(), o.label()))
            .collect();

        let v_ty = view.clone();
        let bp_ty = base_params.clone();
        card = card.child(
            NodeField::dropdown_options(
                "data_type",
                ty_options,
                Some(SharedString::from(data_type.as_str())),
            )
            .label("Type")
            .on_select(move |val, _, cx| {
                if let Some(next_ty) = CompareDataType::parse(val.as_ref()) {
                    let mut next = bp_ty.clone();
                    if let NodeParams::Compare {
                        ref mut data_type, ..
                    } = next
                    {
                        *data_type = next_ty;
                    }
                    v_ty.update(cx, |this, cx| {
                        this.set_node_params(obj_id, next, false, cx);
                    });
                }
            }),
        );

        let v_op = view.clone();
        let bp_op = base_params.clone();
        card = card.child(
            NodeField::dropdown_options("op", op_options, Some(SharedString::from(op.as_str())))
                .label("Op")
                .on_select(move |val, _, cx| {
                    if let Some(next_op) = CompareOp::parse(val.as_ref()) {
                        let mut next = bp_op.clone();
                        if let NodeParams::Compare { ref mut op, .. } = next {
                            *op = next_op;
                        }
                        v_op.update(cx, |this, cx| {
                            this.set_node_params(obj_id, next, false, cx);
                        });
                    }
                }),
        );

        if data_type == CompareDataType::Vec2 {
            let mode_options: Vec<DropdownOption> = CompareVecMode::ALL
                .iter()
                .map(|m| DropdownOption::new(m.as_str(), m.label()))
                .collect();
            let v_vm = view.clone();
            let bp_vm = base_params.clone();
            card = card.child(
                NodeField::dropdown_options(
                    "vec_mode",
                    mode_options,
                    Some(SharedString::from(vec_mode.as_str())),
                )
                .label("Mode")
                .on_select(move |val, _, cx| {
                    if let Some(next_vm) = CompareVecMode::parse(val.as_ref()) {
                        let mut next = bp_vm.clone();
                        if let NodeParams::Compare {
                            ref mut vec_mode, ..
                        } = next
                        {
                            *vec_mode = next_vm;
                        }
                        v_vm.update(cx, |this, cx| {
                            this.set_node_params(obj_id, next, false, cx);
                        });
                    }
                }),
            );
        }

        match data_type {
            CompareDataType::Number => {
                let eff_a = effective_scalar_input(doc, obj_id, SocketKey::A, a_num);
                let eff_b = effective_scalar_input(doc, obj_id, SocketKey::B, b_num);
                let va = view.clone();
                let bp_a = base_params.clone();
                let vb = view.clone();
                let bp_b = base_params.clone();
                card = card
                    .child(
                        NodeField::float(SocketKey::A.as_str(), eff_a, -10_000.0..=10_000.0)
                            .label("A")
                            .step(0.1)
                            .precision(2)
                            .on_change(move |val, _, cx| {
                                let mut next = bp_a.clone();
                                if let NodeParams::Compare { ref mut a_num, .. } = next {
                                    *a_num = val;
                                }
                                va.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next, true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::B.as_str(), eff_b, -10_000.0..=10_000.0)
                            .label("B")
                            .step(0.1)
                            .precision(2)
                            .on_change(move |val, _, cx| {
                                let mut next = bp_b.clone();
                                if let NodeParams::Compare { ref mut b_num, .. } = next {
                                    *b_num = val;
                                }
                                vb.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next, true, cx);
                                });
                            }),
                    );
            }
            CompareDataType::Vec2 => {
                let eff_a = effective_vec2_input(doc, obj_id, SocketKey::A, a_vec);
                let eff_b = effective_vec2_input(doc, obj_id, SocketKey::B, b_vec);
                let va = view.clone();
                let bp_a = base_params.clone();
                let vb = view.clone();
                let bp_b = base_params.clone();
                card = card
                    .child(
                        NodeField::vec2(SocketKey::A.as_str(), eff_a, -10_000.0..=10_000.0)
                            .label("A")
                            .step(1.0)
                            .precision(2)
                            .on_change(move |val, _, cx| {
                                let mut next = bp_a.clone();
                                if let NodeParams::Compare { ref mut a_vec, .. } = next {
                                    *a_vec = [
                                        val.first().copied().unwrap_or(0.0),
                                        val.get(1).copied().unwrap_or(0.0),
                                    ];
                                }
                                va.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next, true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::vec2(SocketKey::B.as_str(), eff_b, -10_000.0..=10_000.0)
                            .label("B")
                            .step(1.0)
                            .precision(2)
                            .on_change(move |val, _, cx| {
                                let mut next = bp_b.clone();
                                if let NodeParams::Compare { ref mut b_vec, .. } = next {
                                    *b_vec = [
                                        val.first().copied().unwrap_or(0.0),
                                        val.get(1).copied().unwrap_or(0.0),
                                    ];
                                }
                                vb.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next, true, cx);
                                });
                            }),
                    );
            }
            CompareDataType::Color => {
                let eff_a = effective_color_input(doc, obj_id, SocketKey::A, a_color);
                let eff_b = effective_color_input(doc, obj_id, SocketKey::B, b_color);
                let va = view.clone();
                let bp_a = base_params.clone();
                let vb = view.clone();
                let bp_b = base_params.clone();
                card = card
                    .child(
                        NodeField::color(
                            SocketKey::A.as_str(),
                            ui_color(duckx_core::Rgba::new(eff_a[0], eff_a[1], eff_a[2], eff_a[3])),
                        )
                        .label("A")
                        .on_change(move |c, _, cx| {
                            let rgba = core_rgba(c);
                            let mut next = bp_a.clone();
                            if let NodeParams::Compare {
                                ref mut a_color, ..
                            } = next
                            {
                                *a_color = [rgba.r, rgba.g, rgba.b, rgba.a];
                            }
                            va.update(cx, |this, cx| {
                                this.set_node_params(obj_id, next, false, cx);
                            });
                        }),
                    )
                    .child(
                        NodeField::color(
                            SocketKey::B.as_str(),
                            ui_color(duckx_core::Rgba::new(eff_b[0], eff_b[1], eff_b[2], eff_b[3])),
                        )
                        .label("B")
                        .on_change(move |c, _, cx| {
                            let rgba = core_rgba(c);
                            let mut next = bp_b.clone();
                            if let NodeParams::Compare {
                                ref mut b_color, ..
                            } = next
                            {
                                *b_color = [rgba.r, rgba.g, rgba.b, rgba.a];
                            }
                            vb.update(cx, |this, cx| {
                                this.set_node_params(obj_id, next, false, cx);
                            });
                        }),
                    );
            }
            CompareDataType::Text => {
                let eff_a = effective_text_input(doc, obj_id, SocketKey::A, &a_text);
                let eff_b = effective_text_input(doc, obj_id, SocketKey::B, &b_text);
                let va = view.clone();
                let bp_a = base_params.clone();
                let vb = view.clone();
                let bp_b = base_params.clone();
                card = card
                    .child(
                        NodeField::string(SocketKey::A.as_str(), eff_a)
                            .label("A")
                            .on_change(move |s, _, cx| {
                                let mut next = bp_a.clone();
                                if let NodeParams::Compare { ref mut a_text, .. } = next {
                                    *a_text = s;
                                }
                                va.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next, true, cx);
                                });
                            }),
                    )
                    .child(
                        NodeField::string(SocketKey::B.as_str(), eff_b)
                            .label("B")
                            .on_change(move |s, _, cx| {
                                let mut next = bp_b.clone();
                                if let NodeParams::Compare { ref mut b_text, .. } = next {
                                    *b_text = s;
                                }
                                vb.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next, true, cx);
                                });
                            }),
                    );
            }
        }

        if op.uses_epsilon(data_type) {
            let eff_eps = effective_scalar_input(doc, obj_id, SocketKey::EPSILON, epsilon);
            let ve = view.clone();
            let bp_e = base_params;
            card = card.child(
                NodeField::float(SocketKey::EPSILON.as_str(), eff_eps, 0.0..=10_000.0)
                    .label("Epsilon")
                    .step(0.001)
                    .precision(4)
                    .on_change(move |val, _, cx| {
                        let mut next = bp_e.clone();
                        if let NodeParams::Compare {
                            ref mut epsilon, ..
                        } = next
                        {
                            *epsilon = val;
                        }
                        ve.update(cx, |this, cx| {
                            this.set_node_params(obj_id, next, true, cx);
                        });
                    }),
            );
        }

        card.child(
            NodeField::display("result", evaluated)
                .label("Out")
                .socket_type(SocketTypeUi::Bool),
        )
    }

    pub(super) fn populate_if_else_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::IfElse {
            data_type,
            condition,
            ref true_value,
            ref false_value,
        } = *params
        else {
            return card;
        };
        let eff_cond = doc.eval_if_else_condition(obj_id, condition);
        let true_driven = doc.is_driven(obj_id, SocketKey::TRUE);
        let false_driven = doc.is_driven(obj_id, SocketKey::FALSE);

        let ty_options: Vec<DropdownOption> = SocketType::ALL_USER_TYPES
            .iter()
            .map(|ty| DropdownOption::new(ty.as_str(), ty.label()))
            .collect();

        let v_ty = view.clone();
        let v_cond = view.clone();
        let t_clone = true_value.clone();
        let f_clone = false_value.clone();
        card = card
            .child(
                NodeField::dropdown_options(
                    "data_type",
                    ty_options,
                    Some(SharedString::from(data_type.as_str())),
                )
                .label("Type")
                .on_select(move |val, _, cx| {
                    if let Some(next_ty) = SocketType::parse(val.as_ref())
                        && SocketType::ALL_USER_TYPES.contains(&next_ty)
                    {
                        v_ty.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::IfElse {
                                    data_type: next_ty,
                                    condition,
                                    true_value: GroupPortValue::default_for(next_ty),
                                    false_value: GroupPortValue::default_for(next_ty),
                                },
                                false,
                                cx,
                            );
                        });
                    }
                }),
            )
            .child(
                NodeField::bool(SocketKey::CONDITION.as_str(), eff_cond)
                    .label("Condition")
                    .on_change(move |next, _, cx| {
                        v_cond.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::IfElse {
                                    data_type,
                                    condition: next,
                                    true_value: t_clone.clone(),
                                    false_value: f_clone.clone(),
                                },
                                false,
                                cx,
                            );
                        });
                    }),
            )
            .child(port_value_field(
                SocketKey::TRUE.as_str(),
                "True",
                data_type,
                true_value,
                true_driven,
                eff_cond,
                obj_id,
                doc,
                true,
                condition,
                false_value,
                view,
            ))
            .child(port_value_field(
                SocketKey::FALSE.as_str(),
                "False",
                data_type,
                false_value,
                false_driven,
                !eff_cond,
                obj_id,
                doc,
                false,
                condition,
                true_value,
                view,
            ));

        let out_summary = match data_type {
            SocketType::Number | SocketType::Bool | SocketType::Text | SocketType::Vec2 => {
                scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::RESULT))
            }
            SocketType::Color => {
                if doc
                    .eval_color_output(obj_id, SocketKey::RESULT)
                    .is_some()
                {
                    if eff_cond { "True" } else { "False" }.to_string()
                } else {
                    "—".to_string()
                }
            }
            SocketType::Image
        | SocketType::Path
        | SocketType::Style
        | SocketType::Object
        | SocketType::Handle
        | SocketType::Any => {
                if eff_cond { "True" } else { "False" }.to_string()
            }
        };
        card.child(
            NodeField::display("result", out_summary)
                .label("Out")
                .socket_type(socket_type_to_ui(data_type)),
        )
    }
}
