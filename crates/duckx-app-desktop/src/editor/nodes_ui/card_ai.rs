//! Node card bodies for [`NodeKind::Prompt`] and [`NodeKind::Ai`].

use std::path::Path;

use duckx_core::{AiOutputMode, Document, Payload, PromptAttachment};
use gpui::StatefulInteractiveElement;
use gpui_duckx::{ButtonVariant, DropdownItem, DropdownOption, NodeStatusKind, to_hsla};

use super::*;

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

fn canvas_object_chip_icon(payload: &Payload) -> &'static str {
    match payload {
        Payload::Image(_) => "photo",
        Payload::Svg(_) => "vector",
        Payload::Text(_) => "file-text",
        Payload::Markdown(_) => "markdown",
        Payload::CodeBlock(_) => "code",
        Payload::Node(n) => match n.kind() {
            NodeKind::Prompt => "prompt",
            NodeKind::Ai => "sparkles",
            NodeKind::ImageInput => "photo",
            _ => "box",
        },
        _ => "box",
    }
}

fn file_chip_icon(path: &str) -> &'static str {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff" | "exr") => {
            "photo"
        }
        Some("svg") => "vector",
        Some(
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "json" | "toml" | "yaml" | "yml" | "html"
            | "css" | "sql" | "sh",
        ) => "code",
        _ => "file",
    }
}

impl Editor {
    pub(super) fn populate_prompt_card(
        &self,
        card: NodeCard,
        ctx: &NodeCardParamCtx<'_>,
        text: &str,
        attachments: &[PromptAttachment],
    ) -> NodeCard {
        let obj_id = ctx.obj_id;
        let doc = ctx.doc;
        let view = ctx.view;
        let scale = (ctx.zoom * ctx.node.content_scale).max(0.05);
        let scaled = ctx.theme.scaled(scale);
        let density = ctx.density;
        let sizes = scaled.control_sizes(density);
        let id_prefix = format!("prompt-{}", node_key(obj_id));

        // Estimate multiline text box height so the field grows cleanly with content.
        let inner_w = (ctx.card_width - 24.0).max(120.0);
        let chars_per_line = ((inner_w - sizes.inset_x_compact * 2.0 / scale)
            / (ctx.theme.typography.md * 0.56))
            .max(16.0) as usize;
        let est_lines = if text.is_empty() {
            2usize
        } else {
            text.split('\n')
                .map(|line| line.chars().count().div_ceil(chars_per_line).max(1))
                .sum::<usize>()
                .max(2)
        };
        let line_h = (scaled.typography.md * 1.45).max(1.0);
        let pad_y = scaled.frame.medium.padding * 1.5;
        let box_h = (est_lines as f32 * line_h + pad_y * 2.0).clamp(48.0 * scale, 180.0 * scale);

        let text_field = div()
            .w_full()
            .h(px(box_h))
            .rounded(px(scaled.frame.small.radius))
            .bg(to_hsla(scaled.field.bg))
            .border_1()
            .border_color(to_hsla(if ctx.prompt_focused {
                scaled.accent
            } else {
                scaled.field.border
            }))
            .overflow_hidden();

        let text_area = if let Some(entity) = self.ai_nodes.prompt_inputs.get(&obj_id) {
            let focus_handle = ctx.prompt_focus_handle.clone();
            text_field
                .cursor(CursorStyle::IBeam)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    if let Some(ref handle) = focus_handle {
                        window.focus(handle, cx);
                    }
                })
                .child(entity.clone())
                .into_any_element()
        } else {
            let placeholder = if text.is_empty() {
                "Write prompt…"
            } else {
                text
            };
            text_field
                .px(px(sizes.inset_x_compact))
                .py(px(pad_y))
                .child(
                    UiText::new(placeholder.to_string())
                        .md()
                        .color(if text.is_empty() {
                            scaled.text.muted
                        } else {
                            scaled.text.primary
                        })
                        .theme(scaled.clone()),
                )
                .into_any_element()
        };

        // `[+]` attach popover trigger (`Pick on canvas` / `Browse File`)
        let pop_open = self.ai_nodes.attach_popover == Some(obj_id);
        let is_picking_this = self.ai_nodes.picking_node == Some(obj_id);
        let v_toggle = view.clone();
        let attach_trigger = Button::icon_square("plus")
            .id(SharedString::from(format!("{id_prefix}-attach-btn")))
            .compact()
            .variant(if pop_open || is_picking_this {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            })
            .tooltip("Add attachment")
            .on_click(move |_, cx| {
                v_toggle.update(cx, |this, cx| {
                    this.nodes.output_popover = None;
                    this.nodes.color_ramp_tools_popover = None;
                    this.nodes.model_info_popover = None;
                    this.ai_nodes.attach_popover =
                        if this.ai_nodes.attach_popover == Some(obj_id) {
                            None
                        } else {
                            Some(obj_id)
                        };
                    cx.notify();
                });
            })
            .theme(scaled.clone())
            .density(density);

        let menu_items: Vec<AnyElement> = if pop_open {
            let v_pick = view.clone();
            let v_browse = view.clone();
            vec![
                Button::list_row("Pick on canvas", "")
                    .id(SharedString::from(format!("{id_prefix}-attach-pick")))
                    .icon("pointer-plus")
                    .small()
                    .tooltip("Pick an object on canvas (Shift+Click for multiple)")
                    .on_click(move |window, cx| {
                        v_pick.update(cx, |this, cx| {
                            this.start_prompt_node_pick(obj_id, window, cx);
                        });
                    })
                    .theme(ctx.theme.clone())
                    .density(density)
                    .into_any_element(),
                Button::list_row("Browse File", "")
                    .id(SharedString::from(format!("{id_prefix}-attach-browse")))
                    .icon("folder")
                    .small()
                    .tooltip("Attach one or more local files")
                    .on_click(move |window, cx| {
                        v_browse.update(cx, |this, cx| {
                            this.browse_prompt_node_files(obj_id, window, cx);
                        });
                    })
                    .theme(ctx.theme.clone())
                    .density(density)
                    .into_any_element(),
            ]
        } else {
            Vec::new()
        };

        let v_close = view.clone();
        let attach_popover = Popover::new(SharedString::from(format!("{id_prefix}-attach-pop")))
            .trigger(attach_trigger)
            .open(pop_open)
            .placement(PopoverPlacement::BottomLeft)
            .width(px(180.0))
            .col()
            .on_close(move |_, cx| {
                v_close.update(cx, |this, cx| {
                    if this.ai_nodes.attach_popover == Some(obj_id) {
                        this.ai_nodes.attach_popover = None;
                        cx.notify();
                    }
                });
            })
            .theme(ctx.theme.clone())
            .density(density)
            .children(menu_items);

        let mut footer = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(scaled.frame.gap(FrameTier::Small)))
            .child(attach_popover);

        for (idx, att) in attachments.iter().enumerate() {
            let (icon_name, label, is_accent, is_warning) = match att {
                PromptAttachment::CanvasObject { key } => {
                    if let Some(target_id) = doc.object_by_key(key.trim())
                        && let Some(payload) = doc.object_payload_ref(target_id)
                    {
                        let name = doc
                            .object(target_id)
                            .map(|o| o.name().trim().to_string())
                            .filter(|n| !n.is_empty())
                            .unwrap_or_else(|| duckx_core::payload_kind(payload).to_string());
                        (
                            canvas_object_chip_icon(payload),
                            truncate_preview(&name, 20),
                            true,
                            false,
                        )
                    } else {
                        (
                            "alert-triangle",
                            format!("{} (missing)", truncate_preview(key, 12)),
                            false,
                            true,
                        )
                    }
                }
                PromptAttachment::File { path } => {
                    let name = Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .filter(|n| !n.is_empty())
                        .unwrap_or(path.as_str());
                    (file_chip_icon(path), truncate_preview(name, 20), false, false)
                }
            };

            let chip_bg = if is_warning {
                scaled.status.warning.opacity(0.16)
            } else if is_accent {
                scaled.accent.opacity(0.14)
            } else {
                scaled.panel.bg
            };
            let chip_border = if is_warning {
                scaled.status.warning.opacity(0.45)
            } else if is_accent {
                scaled.accent.opacity(0.35)
            } else {
                scaled.field.border
            };
            let chip_fg = if is_warning {
                scaled.status.warning
            } else if is_accent {
                scaled.accent
            } else {
                scaled.text.secondary
            };

            let v_remove = view.clone();
            let chip = div()
                .id(SharedString::from(format!("{id_prefix}-att-{idx}")))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0 * scale))
                .px(px(6.0 * scale))
                .py(px(2.0 * scale))
                .rounded(px(scaled.frame.small.radius))
                .bg(to_hsla(chip_bg))
                .border_1()
                .border_color(to_hsla(chip_border))
                .max_w(px((ctx.card_width - 48.0).max(80.0)))
                .child(
                    Icon::new(icon_name)
                        .size(px(12.0 * scale))
                        .color(chip_fg)
                        .theme(scaled.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(
                            UiText::new(label)
                                .xs()
                                .color(scaled.text.primary)
                                .theme(scaled.clone()),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}-att-rm-{idx}")))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            v_remove.update(cx, |this, cx| {
                                this.remove_prompt_attachment(obj_id, idx, cx);
                            });
                        })
                        .child(
                            Icon::new("x")
                                .size(px(11.0 * scale))
                                .color(scaled.text.muted)
                                .theme(scaled.clone()),
                        ),
                );
            footer = footer.child(chip);
        }

        if is_picking_this {
            let v_cancel = view.clone();
            footer = footer.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0 * scale))
                    .px(px(6.0 * scale))
                    .py(px(2.0 * scale))
                    .rounded(px(scaled.frame.small.radius))
                    .bg(to_hsla(scaled.accent.opacity(0.18)))
                    .border_1()
                    .border_color(to_hsla(scaled.accent))
                    .child(
                        Icon::new("pointer-plus")
                            .size(px(12.0 * scale))
                            .color(scaled.accent)
                            .theme(scaled.clone()),
                    )
                    .child(
                        UiText::new("Picking…")
                            .xs()
                            .color(scaled.accent)
                            .theme(scaled.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{id_prefix}-pick-stop")))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                v_cancel.update(cx, |this, cx| {
                                    this.cancel_prompt_node_pick(cx);
                                });
                            })
                            .child(
                                Icon::new("x")
                                    .size(px(11.0 * scale))
                                    .color(scaled.accent)
                                    .theme(scaled.clone()),
                            ),
                    ),
            );
        }

        let composer = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(scaled.frame.gap(FrameTier::Medium)))
            .child(text_area)
            .child(footer);

        card.child(NodeField::custom("prompt-composer", composer))
    }

    pub(super) fn populate_ai_card(
        &self,
        mut card: NodeCard,
        obj_id: ObjectId,
        ai: &duckx_core::AiNodeParams,
        doc: &Document,
        view: &gpui::Entity<Self>,
    ) -> NodeCard {
        let running = self.ai_nodes.is_running(obj_id);
        if let Some(status) = self.ai_nodes.status_for(obj_id) {
            card = card.child(NodeField::status("status", NodeStatusKind::Info, status));
        } else if let Some(err) = self.ai_nodes.error_for(obj_id) {
            card = card.child(NodeField::status(
                "error",
                NodeStatusKind::Error,
                truncate_preview(err, 120),
            ));
        }

        // Output Mode selector
        let inferred_mode =
            super::super::ai_nodes::infer_ai_output_mode(doc, obj_id, AiOutputMode::Auto);
        let mode_opts: Vec<DropdownItem> = AiOutputMode::ALL
            .iter()
            .map(|m| {
                let label = if *m == AiOutputMode::Auto && inferred_mode != AiOutputMode::Auto {
                    format!("Auto ({})", inferred_mode.label())
                } else {
                    m.label().to_string()
                };
                DropdownItem::Option(DropdownOption::new(m.as_str(), label))
            })
            .collect();
        let v_mode = view.clone();
        let ai_for_mode = ai.clone();
        card = card.child(
            NodeField::dropdown(
                "output_mode",
                mode_opts,
                Some(ai.output_mode.as_str().into()),
            )
            .label("Output")
            .on_select(move |val, _, cx| {
                if let Some(next_mode) = AiOutputMode::parse(val.as_ref()) {
                    let mut next = ai_for_mode.clone();
                    next.output_mode = next_mode;
                    v_mode.update(cx, |this, cx| {
                        this.set_node_params(obj_id, NodeParams::Ai(next), false, cx);
                    });
                }
            }),
        );

        // Model selector
        let mut model_opts = vec![DropdownItem::Option(DropdownOption::new("", "Default"))];
        for m in self.ai.available_models() {
            model_opts.push(DropdownItem::Option(DropdownOption::new(m.clone(), m)));
        }
        let v_model = view.clone();
        let ai_for_model = ai.clone();
        card = card.child(
            NodeField::dropdown("model", model_opts, Some(ai.model.clone().into()))
                .label("Model")
                .on_select(move |val, _, cx| {
                    let mut next = ai_for_model.clone();
                    next.model = val.to_string();
                    v_model.update(cx, |this, cx| {
                        this.set_node_params(obj_id, NodeParams::Ai(next), false, cx);
                    });
                }),
        );

        // Wired Prompt status (AI Node consumes prompt + attachments from Prompt node only)
        let prompt_feed = doc
            .input_feeds(obj_id)
            .into_iter()
            .find(|(to_sock, _, _)| *to_sock == SocketKey::PROMPT);
        let (prompt_kind, prompt_summary) = match prompt_feed {
            Some((_, from_obj, _)) => match doc.object_payload_ref(from_obj) {
                Some(Payload::Node(n)) => match &n.params {
                    NodeParams::Prompt { text, attachments } => {
                        let count = attachments.len();
                        let summary = if count > 0 {
                            let noun = if count == 1 { "file" } else { "files" };
                            format!("Prompt wired · {count} {noun}")
                        } else if !text.trim().is_empty() {
                            truncate_preview(text, 32)
                        } else {
                            "Prompt wired".to_string()
                        };
                        (NodeStatusKind::Driven, summary)
                    }
                    _ => (NodeStatusKind::Driven, "Prompt wired".to_string()),
                },
                _ => (NodeStatusKind::Driven, "Prompt wired".to_string()),
            },
            None => (NodeStatusKind::Info, "Connect a Prompt node".to_string()),
        };
        card = card.child(NodeField::status("prompt-status", prompt_kind, prompt_summary));

        // Run / Stop + Place actions
        let v_run = view.clone();
        let v_place = view.clone();
        let has_output = Editor::ai_node_has_output(ai);
        card = card.child(
            NodeField::row("actions")
                .child(
                    NodeField::button("run", if running { "Stop" } else { "Run" })
                        .icon(if running { "player-stop" } else { "player-play" })
                        .tooltip(if running {
                            "Cancel running AI request"
                        } else {
                            "Run AI node manually"
                        })
                        .on_click(move |_, cx| {
                            v_run.update(cx, |this, cx| {
                                if this.ai_nodes.is_running(obj_id) {
                                    this.cancel_ai_node(obj_id, cx);
                                } else {
                                    this.run_ai_node(obj_id, cx);
                                }
                            });
                        }),
                )
                .fixed_child(
                    NodeField::button("place", "Place")
                        .icon("plus")
                        .disabled(!has_output || running)
                        .fill_width(false)
                        .tooltip("Place AI output on canvas")
                        .on_click(move |window, cx| {
                            v_place.update(cx, |this, cx| {
                                this.place_ai_node_output_on_canvas(obj_id, window, cx);
                            });
                        }),
                ),
        );

        // Compact output preview
        if ai.last_image_asset.is_some() {
            card = card.child(NodeField::status(
                "out-img",
                NodeStatusKind::Success,
                "Image output ready",
            ));
        }
        if !ai.last_svg.trim().is_empty() {
            card = card.child(NodeField::status(
                "out-svg",
                NodeStatusKind::Success,
                format!("SVG ready ({} bytes)", ai.last_svg.len()),
            ));
        }
        if !ai.last_text.trim().is_empty() {
            card = card.child(
                NodeField::display("out-text", truncate_preview(&ai.last_text, 140))
                    .label("Output"),
            );
        }

        card
    }
}
