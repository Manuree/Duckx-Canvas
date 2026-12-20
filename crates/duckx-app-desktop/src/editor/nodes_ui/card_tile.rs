use super::*;

fn tile_params(
    size_mode: TileSizeMode,
    columns: u32,
    rows: u32,
    mirror_x: bool,
    mirror_y: bool,
    offset_x: f32,
    offset_y: f32,
) -> NodeParams {
    NodeParams::Tile {
        size_mode,
        columns,
        rows,
        mirror_x,
        mirror_y,
        offset_x,
        offset_y,
    }
}

impl Editor {
    pub(super) fn populate_tile_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        params: &NodeParams,
        doc: &duckx_core::Document,
        view: &gpui::Entity<Editor>,
    ) -> NodeCard {
        let NodeParams::Tile {
            size_mode,
            columns,
            rows,
            mirror_x,
            mirror_y,
            offset_x,
            offset_y,
        } = *params
        else {
            return card;
        };

        let mode_idx = TileSizeMode::ALL
            .iter()
            .position(|m| *m == size_mode)
            .unwrap_or(0);
        let eff_cols = tile_count_from_number(effective_scalar_input(
            doc,
            obj_id,
            SocketKey::COLUMNS,
            columns as f32,
        ));
        let eff_rows = tile_count_from_number(effective_scalar_input(
            doc,
            obj_id,
            SocketKey::ROWS,
            rows as f32,
        ));
        let eff_ox = effective_scalar_input(doc, obj_id, SocketKey::OFFSET_X, offset_x);
        let eff_oy = effective_scalar_input(doc, obj_id, SocketKey::OFFSET_Y, offset_y);

        let v_mode = view.clone();
        let v_cols = view.clone();
        let v_rows = view.clone();
        let v_mx = view.clone();
        let v_my = view.clone();
        let v_ox = view.clone();
        let v_oy = view.clone();

        card = card
            .child(
                NodeField::segmented(
                    "size_mode",
                    TileSizeMode::ALL
                        .iter()
                        .map(|m| SegmentedOption::new(m.label()))
                        .collect(),
                    mode_idx,
                )
                .label("Mode")
                .show_label(false)
                .on_select(move |next_idx, _, cx| {
                    if let Some(&next_mode) = TileSizeMode::ALL.get(next_idx) {
                        v_mode.update(cx, |this, cx| {
                            this.set_node_params(
                                obj_id,
                                tile_params(
                                    next_mode, columns, rows, mirror_x, mirror_y, offset_x,
                                    offset_y,
                                ),
                                false,
                                cx,
                            );
                        });
                    }
                }),
            )
            .child(
                NodeField::row("counts")
                    .child(
                        NodeField::int(
                            SocketKey::COLUMNS.as_str(),
                            eff_cols as i32,
                            TILE_COUNT_MIN as i32..=TILE_COUNT_MAX as i32,
                        )
                        .socket_key(Some(SharedString::from(SocketKey::COLUMNS.as_str())))
                        .label("X")
                        .tooltip("Horizontal tile count (columns)")
                        .on_change(move |next, _, cx| {
                            let next_cols = (next.max(TILE_COUNT_MIN as i32) as u32)
                                .min(TILE_COUNT_MAX);
                            v_cols.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    tile_params(
                                        size_mode, next_cols, rows, mirror_x, mirror_y, offset_x,
                                        offset_y,
                                    ),
                                    true,
                                    cx,
                                );
                            });
                        }),
                    )
                    .child(
                        NodeField::int(
                            SocketKey::ROWS.as_str(),
                            eff_rows as i32,
                            TILE_COUNT_MIN as i32..=TILE_COUNT_MAX as i32,
                        )
                        .socket_key(Some(SharedString::from(SocketKey::ROWS.as_str())))
                        .label("Y")
                        .tooltip("Vertical tile count (rows)")
                        .on_change(move |next, _, cx| {
                            let next_rows = (next.max(TILE_COUNT_MIN as i32) as u32)
                                .min(TILE_COUNT_MAX);
                            v_rows.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    tile_params(
                                        size_mode, columns, next_rows, mirror_x, mirror_y,
                                        offset_x, offset_y,
                                    ),
                                    true,
                                    cx,
                                );
                            });
                        }),
                    ),
            )
            .child(
                NodeField::row("mirror")
                    .child(
                        NodeField::bool("mirror_x", mirror_x)
                            .label("Mirror X")
                            .tooltip("Flip odd columns horizontally")
                            .on_change(move |next, _, cx| {
                                v_mx.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        tile_params(
                                            size_mode, columns, rows, next, mirror_y, offset_x,
                                            offset_y,
                                        ),
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::bool("mirror_y", mirror_y)
                            .label("Mirror Y")
                            .tooltip("Flip odd rows vertically")
                            .on_change(move |next, _, cx| {
                                v_my.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        tile_params(
                                            size_mode, columns, rows, mirror_x, next, offset_x,
                                            offset_y,
                                        ),
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    ),
            )
            .child(
                NodeField::row("offset")
                    .child(
                        NodeField::float(SocketKey::OFFSET_X.as_str(), eff_ox, -1.0..=1.0)
                            .socket_key(Some(SharedString::from(SocketKey::OFFSET_X.as_str())))
                            .label("Off X")
                            .step(0.05)
                            .precision(2)
                            .tooltip("Horizontal stagger on odd rows (0.5 = brick)")
                            .on_change(move |next, _, cx| {
                                v_ox.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        tile_params(
                                            size_mode, columns, rows, mirror_x, mirror_y, next,
                                            offset_y,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::OFFSET_Y.as_str(), eff_oy, -1.0..=1.0)
                            .socket_key(Some(SharedString::from(SocketKey::OFFSET_Y.as_str())))
                            .label("Off Y")
                            .step(0.05)
                            .precision(2)
                            .tooltip("Vertical stagger on odd columns (0.5 = stagger)")
                            .on_change(move |next, _, cx| {
                                v_oy.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        tile_params(
                                            size_mode, columns, rows, mirror_x, mirror_y, offset_x,
                                            next,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    ),
            );

        if let Some((src_w, src_h)) = doc.wired_image_pixel_size(obj_id, SocketKey::IMAGE) {
            match tile_output_size(src_w, src_h, eff_cols, eff_rows, size_mode) {
                Ok((out_w, out_h)) => {
                    card = card.child(
                        NodeField::display("output", format!("{out_w} × {out_h}"))
                            .label("Output")
                            .mono(true),
                    );
                }
                Err(msg) => {
                    card = card.child(NodeField::status("limit", NodeStatusKind::Warning, msg));
                }
            }
        }

        card
    }
}
