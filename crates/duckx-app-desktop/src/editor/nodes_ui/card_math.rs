use super::*;

fn node_has_image_input(doc: &duckx_core::Document, obj_id: ObjectId) -> bool {
    doc.connections_to(obj_id).into_iter().any(|(_, conn)| {
        doc.get_socket(conn.from_object, conn.from_socket, SocketDir::Out)
            .is_some_and(|def| def.ty == SocketType::Image)
    })
}

fn math_op_dropdown_items() -> Vec<DropdownItem> {
    let mut items = Vec::with_capacity(MathOp::ALL.len() + MathOp::GROUPS.len() * 2);
    for (idx, (group, ops)) in MathOp::GROUPS.iter().enumerate() {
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

fn vector_math_op_dropdown_items() -> Vec<DropdownItem> {
    let mut items = Vec::with_capacity(VectorMathOp::ALL.len() + VectorMathOp::GROUPS.len() * 2);
    for (idx, (group, ops)) in VectorMathOp::GROUPS.iter().enumerate() {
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

fn effective_vec3_input(
    doc: &duckx_core::Document,
    obj_id: ObjectId,
    socket: SocketKey,
    fallback: [f32; 3],
) -> [f32; 3] {
    if let Some((from_object, from_socket)) = doc.effective_input(obj_id, socket)
        && let Some(val) = doc.eval_lightweight_output(from_object, from_socket)
        && let Some((vx, vy)) = val.as_vec2()
    {
        return [vx, vy, fallback[2]];
    }
    fallback
}

fn format_math_output_summary(
    doc: &duckx_core::Document,
    obj_id: ObjectId,
    has_image: bool,
    scalar: f32,
) -> (String, SocketTypeUi) {
    if has_image {
        let label = doc
            .connections_to(obj_id)
            .into_iter()
            .find_map(|(_, conn)| doc.wired_image_pixel_size(obj_id, conn.to_socket))
            .map(|(w, h)| format!("{w} × {h}"))
            .unwrap_or_else(|| "Image".to_string());
        (label, SocketTypeUi::Image)
    } else {
        (format!("{scalar:.3}"), SocketTypeUi::Number)
    }
}

impl Editor {
    pub(super) fn populate_math_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::Math {
            op,
            a,
            b,
            c,
            clamp,
        } = *params
        else {
            return card;
        };
        let eff_a = effective_scalar_input(doc, obj_id, SocketKey::A, a);
        let eff_b = effective_scalar_input(doc, obj_id, SocketKey::B, b);
        let eff_c = effective_scalar_input(doc, obj_id, SocketKey::C, c);
        let (lbl_a, lbl_b, lbl_c) = op.input_labels();
        let arity = op.arity();
        let has_image = node_has_image_input(doc, obj_id);
        let (out_text, out_ty) =
            format_math_output_summary(doc, obj_id, has_image, op.eval3(eff_a, eff_b, eff_c, clamp));

        let v_op = view.clone();
        let v_clamp = view.clone();
        let v_a = view.clone();
        let v_b = view.clone();
        let v_c = view.clone();

        card = card
            .child(
                NodeField::dropdown(
                    "op",
                    math_op_dropdown_items(),
                    Some(SharedString::from(op.as_str())),
                )
                .label("Op")
                .show_label(false)
                .searchable(true)
                .search_placeholder("Search math op…")
                .max_menu_height(px(320.0))
                .on_select(move |val, _, cx| {
                    if let Some(next_op) = MathOp::parse(val.as_ref()) {
                        v_op.update(cx, |this, cx| {
                            this.set_node_math_op(obj_id, next_op, cx);
                        });
                    }
                }),
            )
            .child(
                NodeField::bool("clamp", clamp)
                    .label("Clamp")
                    .tooltip("Clamp output to 0.0–1.0")
                    .on_change(move |next, _, cx| {
                        v_clamp.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::Math {
                                    op,
                                    a,
                                    b,
                                    c,
                                    clamp: next,
                                },
                                false,
                                cx,
                            );
                        });
                    }),
            )
            .child(
                NodeField::float(SocketKey::A.as_str(), eff_a, -10_000.0..=10_000.0)
                    .label(lbl_a)
                    .step(0.1)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        v_a.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::Math {
                                    op,
                                    a: next,
                                    b,
                                    c,
                                    clamp,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );
        if arity >= 2 {
            card = card.child(
                NodeField::float(SocketKey::B.as_str(), eff_b, -10_000.0..=10_000.0)
                    .label(lbl_b)
                    .step(0.1)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        v_b.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::Math {
                                    op,
                                    a,
                                    b: next,
                                    c,
                                    clamp,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );
        }
        if arity >= 3 {
            card = card.child(
                NodeField::float(SocketKey::C.as_str(), eff_c, -10_000.0..=10_000.0)
                    .label(lbl_c)
                    .step(0.1)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        v_c.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::Math {
                                    op,
                                    a,
                                    b,
                                    c: next,
                                    clamp,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );
        }
        card.child(
            NodeField::display("result", out_text)
                .label("Out")
                .socket_type(out_ty),
        )
    }

    pub(super) fn populate_vector_math_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::VectorMath {
            op,
            space,
            a,
            b,
            c,
            scale,
        } = *params
        else {
            return card;
        };
        let eff_a = effective_vec3_input(doc, obj_id, SocketKey::VECTOR_A, a);
        let eff_b = effective_vec3_input(doc, obj_id, SocketKey::VECTOR_B, b);
        let eff_c = effective_vec3_input(doc, obj_id, SocketKey::VECTOR_C, c);
        let eff_scale = effective_scalar_input(doc, obj_id, SocketKey::SCALE, scale);
        let (lbl_a, lbl_b, lbl_c, lbl_s) = op.input_labels();
        let arity = op.vector_arity();
        let has_image = node_has_image_input(doc, obj_id);

        let v_op = view.clone();
        let v_sp = view.clone();
        let v_a = view.clone();
        let v_b = view.clone();
        let v_c = view.clone();
        let v_s = view.clone();

        card = card.child(
            NodeField::dropdown(
                "op",
                vector_math_op_dropdown_items(),
                Some(SharedString::from(op.as_str())),
            )
            .label("Op")
            .show_label(false)
            .searchable(true)
            .search_placeholder("Search vector op…")
            .max_menu_height(px(320.0))
            .on_select(move |val, _, cx| {
                if let Some(next_op) = VectorMathOp::parse(val.as_ref()) {
                    v_op.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::VectorMath {
                                op: next_op,
                                space,
                                a,
                                b,
                                c,
                                scale,
                            },
                            false,
                            cx,
                        );
                    });
                }
            }),
        );
        if has_image {
            card = card.child(
                NodeField::bool("space", space == VectorSpace::Signed)
                    .label("Signed (-1..1)")
                    .tooltip("Decode 8-bit image channels [0..1] to [-1..1] and pack vector results back to [0..1].")
                    .on_change(move |signed, _, cx| {
                        let next_space = if signed {
                            VectorSpace::Signed
                        } else {
                            VectorSpace::Unit
                        };
                        v_sp.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::VectorMath {
                                    op,
                                    space: next_space,
                                    a,
                                    b,
                                    c,
                                    scale,
                                },
                                false,
                                cx,
                            );
                        });
                    }),
            );
        }
        card = card.child(
            NodeField::vec3(SocketKey::VECTOR_A.as_str(), eff_a, -10_000.0..=10_000.0)
                .label(lbl_a)
                .step(0.05)
                .precision(2)
                .show_axis_colors(true)
                .on_change_vec3(move |next, _, cx| {
                    v_a.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::VectorMath {
                                op,
                                space,
                                a: next,
                                b,
                                c,
                                scale,
                            },
                            true,
                            cx,
                        );
                    });
                }),
        );
        if arity >= 2 {
            card = card.child(
                NodeField::vec3(SocketKey::VECTOR_B.as_str(), eff_b, -10_000.0..=10_000.0)
                    .label(lbl_b)
                    .step(0.05)
                    .precision(2)
                    .show_axis_colors(true)
                    .on_change_vec3(move |next, _, cx| {
                        v_b.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::VectorMath {
                                    op,
                                    space,
                                    a,
                                    b: next,
                                    c,
                                    scale,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );
        }
        if arity >= 3 {
            card = card.child(
                NodeField::vec3(SocketKey::VECTOR_C.as_str(), eff_c, -10_000.0..=10_000.0)
                    .label(lbl_c)
                    .step(0.05)
                    .precision(2)
                    .show_axis_colors(true)
                    .on_change_vec3(move |next, _, cx| {
                        v_c.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::VectorMath {
                                    op,
                                    space,
                                    a,
                                    b,
                                    c: next,
                                    scale,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );
        }
        if op.uses_scale() {
            card = card.child(
                NodeField::float(SocketKey::SCALE.as_str(), eff_scale, -10_000.0..=10_000.0)
                    .label(lbl_s)
                    .step(0.05)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        v_s.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::VectorMath {
                                    op,
                                    space,
                                    a,
                                    b,
                                    c,
                                    scale: next,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );
        }

        let (out_text, out_ty) = if has_image {
            format_math_output_summary(doc, obj_id, true, 0.0)
        } else if op.is_scalar_output() {
            (
                format!("{:.3}", op.eval_scalar(eff_a, eff_b)),
                SocketTypeUi::Number,
            )
        } else {
            let v = op.eval_vec(eff_a, eff_b, eff_c, eff_scale);
            (
                format!("{:.2}, {:.2}, {:.2}", v[0], v[1], v[2]),
                SocketTypeUi::Vec2,
            )
        };
        card.child(
            NodeField::display("result", out_text)
                .label("Out")
                .socket_type(out_ty),
        )
    }

    pub(super) fn populate_map_range_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::MapRange {
            interpolation,
            clamp,
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
        } = *params
        else {
            return card;
        };
        let eff_v = effective_scalar_input(doc, obj_id, SocketKey::VALUE, value);
        let eff_fn = effective_scalar_input(doc, obj_id, SocketKey::FROM_MIN, from_min);
        let eff_fx = effective_scalar_input(doc, obj_id, SocketKey::FROM_MAX, from_max);
        let eff_tn = effective_scalar_input(doc, obj_id, SocketKey::TO_MIN, to_min);
        let eff_tx = effective_scalar_input(doc, obj_id, SocketKey::TO_MAX, to_max);
        let eff_st = effective_scalar_input(doc, obj_id, SocketKey::STEPS, steps);
        let has_image = node_has_image_input(doc, obj_id);
        let evaluated = eval_map_range(
            interpolation,
            clamp,
            eff_v,
            eff_fn,
            eff_fx,
            eff_tn,
            eff_tx,
            eff_st,
        );
        let (out_text, out_ty) = format_math_output_summary(doc, obj_id, has_image, evaluated);

        let v_interp = view.clone();
        let v_clamp = view.clone();
        let v_val = view.clone();
        let v_fn = view.clone();
        let v_fx = view.clone();
        let v_tn = view.clone();
        let v_tx = view.clone();
        let v_st = view.clone();

        card = card.child(
            NodeField::dropdown_options(
                "interpolation",
                enum_dropdown_options(
                    &MapRangeInterpolation::ALL,
                    |m| m.as_str(),
                    |m| m.label(),
                ),
                Some(SharedString::from(interpolation.as_str())),
            )
            .label("Interp")
            .on_select(move |val, _, cx| {
                if let Some(next_i) = MapRangeInterpolation::parse(val.as_ref()) {
                    v_interp.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::MapRange {
                                interpolation: next_i,
                                clamp,
                                value,
                                from_min,
                                from_max,
                                to_min,
                                to_max,
                                steps,
                            },
                            false,
                            cx,
                        );
                    });
                }
            }),
        );
        if !interpolation.always_clamps() {
            card = card.child(
                NodeField::bool("clamp", clamp)
                    .label("Clamp")
                    .tooltip("Clamp output between To Min and To Max")
                    .on_change(move |next, _, cx| {
                        v_clamp.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::MapRange {
                                    interpolation,
                                    clamp: next,
                                    value,
                                    from_min,
                                    from_max,
                                    to_min,
                                    to_max,
                                    steps,
                                },
                                false,
                                cx,
                            );
                        });
                    }),
            );
        }
        card = card
            .child(
                NodeField::float(SocketKey::VALUE.as_str(), eff_v, -10_000.0..=10_000.0)
                    .label("Value")
                    .step(0.05)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        v_val.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::MapRange {
                                    interpolation,
                                    clamp,
                                    value: next,
                                    from_min,
                                    from_max,
                                    to_min,
                                    to_max,
                                    steps,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            )
            .child(
                NodeField::float(SocketKey::FROM_MIN.as_str(), eff_fn, -10_000.0..=10_000.0)
                    .label("From Min")
                    .step(0.05)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        v_fn.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::MapRange {
                                    interpolation,
                                    clamp,
                                    value,
                                    from_min: next,
                                    from_max,
                                    to_min,
                                    to_max,
                                    steps,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            )
            .child(
                NodeField::float(SocketKey::FROM_MAX.as_str(), eff_fx, -10_000.0..=10_000.0)
                    .label("From Max")
                    .step(0.05)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        v_fx.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::MapRange {
                                    interpolation,
                                    clamp,
                                    value,
                                    from_min,
                                    from_max: next,
                                    to_min,
                                    to_max,
                                    steps,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            )
            .child(
                NodeField::float(SocketKey::TO_MIN.as_str(), eff_tn, -10_000.0..=10_000.0)
                    .label("To Min")
                    .step(0.05)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        v_tn.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::MapRange {
                                    interpolation,
                                    clamp,
                                    value,
                                    from_min,
                                    from_max,
                                    to_min: next,
                                    to_max,
                                    steps,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            )
            .child(
                NodeField::float(SocketKey::TO_MAX.as_str(), eff_tx, -10_000.0..=10_000.0)
                    .label("To Max")
                    .step(0.05)
                    .precision(2)
                    .on_change(move |next, _, cx| {
                        v_tx.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::MapRange {
                                    interpolation,
                                    clamp,
                                    value,
                                    from_min,
                                    from_max,
                                    to_min,
                                    to_max: next,
                                    steps,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );
        if interpolation == MapRangeInterpolation::Stepped {
            card = card.child(
                NodeField::float(SocketKey::STEPS.as_str(), eff_st, 0.0..=1024.0)
                    .label("Steps")
                    .step(1.0)
                    .precision(0)
                    .on_change(move |next, _, cx| {
                        v_st.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                NodeParams::MapRange {
                                    interpolation,
                                    clamp,
                                    value,
                                    from_min,
                                    from_max,
                                    to_min,
                                    to_max,
                                    steps: next,
                                },
                                true,
                                cx,
                            );
                        });
                    }),
            );
        }
        card.child(
            NodeField::display("result", out_text)
                .label("Out")
                .socket_type(out_ty),
        )
    }

    pub(super) fn populate_clamp_card(
        &self,
        card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::Clamp {
            mode,
            value,
            min,
            max,
        } = *params
        else {
            return card;
        };
        let eff_v = effective_scalar_input(doc, obj_id, SocketKey::VALUE, value);
        let eff_min = effective_scalar_input(doc, obj_id, SocketKey::MIN, min);
        let eff_max = effective_scalar_input(doc, obj_id, SocketKey::MAX, max);
        let has_image = node_has_image_input(doc, obj_id);
        let (out_text, out_ty) =
            format_math_output_summary(doc, obj_id, has_image, eval_clamp(mode, eff_v, eff_min, eff_max));
        let mode_idx = ClampMode::ALL
            .iter()
            .position(|m| *m == mode)
            .unwrap_or(0);

        let v_mode = view.clone();
        let v_val = view.clone();
        let v_min = view.clone();
        let v_max = view.clone();

        card.child(
            NodeField::segmented(
                "mode",
                ClampMode::ALL
                    .iter()
                    .map(|m| SegmentedOption::new(m.label()))
                    .collect(),
                mode_idx,
            )
            .label("Mode")
            .show_label(false)
            .on_select(move |idx, _, cx| {
                if let Some(&next_mode) = ClampMode::ALL.get(idx) {
                    v_mode.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::Clamp {
                                mode: next_mode,
                                value,
                                min,
                                max,
                            },
                            false,
                            cx,
                        );
                    });
                }
            }),
        )
        .child(
            NodeField::float(SocketKey::VALUE.as_str(), eff_v, -10_000.0..=10_000.0)
                .label("Value")
                .step(0.05)
                .precision(2)
                .on_change(move |next, _, cx| {
                    v_val.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::Clamp {
                                mode,
                                value: next,
                                min,
                                max,
                            },
                            true,
                            cx,
                        );
                    });
                }),
        )
        .child(
            NodeField::float(SocketKey::MIN.as_str(), eff_min, -10_000.0..=10_000.0)
                .label("Min")
                .step(0.05)
                .precision(2)
                .on_change(move |next, _, cx| {
                    v_min.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::Clamp {
                                mode,
                                value,
                                min: next,
                                max,
                            },
                            true,
                            cx,
                        );
                    });
                }),
        )
        .child(
            NodeField::float(SocketKey::MAX.as_str(), eff_max, -10_000.0..=10_000.0)
                .label("Max")
                .step(0.05)
                .precision(2)
                .on_change(move |next, _, cx| {
                    v_max.update(cx, |this, cx| {
                        this.set_node_params(
                            obj_id,
                            NodeParams::Clamp {
                                mode,
                                value,
                                min,
                                max: next,
                            },
                            true,
                            cx,
                        );
                    });
                }),
        )
        .child(
            NodeField::display("result", out_text)
                .label("Out")
                .socket_type(out_ty),
        )
    }
}
