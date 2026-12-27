//! Create Outline: convert selected Text objects into editable glyph paths.

use super::*;

use duckx_core::{
    AddObject, AddObjectsBatch, ConnectSockets, ConvertTextToPaths, NewObject, NodeParams,
    ObjectId, OpResult, Payload, Rgba, SocketKey, TextPathReplacement, Transform2D, Vec2,
};
use duckx_render::{
    text_to_vector_in_world_with_options, text_to_vector_local_with_options,
    vector_paths_to_svg_output,
};
use gpui_duckx::{ObjectBarButton, ObjectBarItem, UI_FONT_FAMILY};

impl Editor {
    /// Converts every selected Text object into glyph-outline paths in one undo step.
    pub(crate) fn convert_selected_text_to_paths(&mut self, cx: &mut Context<Self>) {
        let Some(ids) = self.uniform_selected_ids(|p| matches!(p, Payload::Text(_))) else {
            self.show_toast(SnackbarKind::Warning, "Select text to create outlines", cx);
            return;
        };

        let fonts = super::rasterize::collect_bundled_fonts(cx);
        let mut replacements = Vec::with_capacity(ids.len());
        let mut skipped_total = 0usize;
        let mut path_count = 0usize;

        for text_id in ids {
            let Some(obj) = self.session.document().object(text_id) else {
                continue;
            };
            let transform = obj.transform();
            let Some(Payload::Text(text)) = self.session.document().object_payload(text_id) else {
                continue;
            };
            match text_to_vector_in_world_with_options(
                &text,
                transform,
                UI_FONT_FAMILY,
                fonts,
                true,
                true,
            ) {
                Ok(imported) => {
                    skipped_total += imported.skipped.len();
                    path_count += imported.items.len();
                    replacements.push(TextPathReplacement {
                        text_id,
                        items: imported.items,
                    });
                }
                Err(err) => {
                    self.show_toast(SnackbarKind::Warning, err, cx);
                    return;
                }
            }
        }

        if replacements.is_empty() {
            self.show_toast(SnackbarKind::Warning, "No outlineable text selected", cx);
            return;
        }

        match self.session.exec(ConvertTextToPaths {
            replacements,
            group_per_text: true,
        }) {
            OpResult::Done(_) => {
                if skipped_total > 0 {
                    self.show_toast(
                        SnackbarKind::Warning,
                        format!(
                            "Created {path_count} path(s); some glyphs skipped ({skipped_total})"
                        ),
                        cx,
                    );
                } else {
                    self.show_toast(
                        SnackbarKind::Info,
                        format!("Created {path_count} outline path(s)"),
                        cx,
                    );
                }
                cx.notify();
            }
            OpResult::Rejected(_) => {
                self.show_toast(SnackbarKind::Error, "Failed to create outlines", cx);
            }
        }
    }

    pub(crate) fn place_outline_from_node(&mut self, node_id: ObjectId, cx: &mut Context<Self>) {
        let split_by_color = match self.session.document().object_payload(node_id) {
            Some(Payload::Node(node)) => match node.params {
                NodeParams::CreateOutline { split_by_color } => split_by_color,
                _ => return,
            },
            _ => return,
        };
        let Some((_, src_text)) = self.session.document().connected_text_source(node_id) else {
            self.show_toast(SnackbarKind::Warning, "Connect a Text source first", cx);
            return;
        };

        let fonts = super::rasterize::collect_bundled_fonts(cx);
        let imported = match text_to_vector_local_with_options(
            &src_text,
            UI_FONT_FAMILY,
            fonts,
            split_by_color,
            true,
        ) {
                Ok(imported) => imported,
                Err(err) => {
                    self.show_toast(SnackbarKind::Warning, err, cx);
                    return;
                }
            };
        if imported.items.is_empty() {
            self.show_toast(SnackbarKind::Warning, "No outlineable glyphs found", cx);
            return;
        }

        let (base_x, base_y) = self
            .session
            .document()
            .world_aabb(node_id)
            .map(|aabb| (aabb.max.x + 32.0, aabb.min.y))
            .unwrap_or((0.0, 0.0));

        let mut items = Vec::with_capacity(imported.items.len());
        for (name, mut path, mut xform) in imported.items {
            let shift = path.shift_to_origin();
            xform.translation = Vec2::new(base_x + shift.x, base_y + shift.y);
            items.push(AddObject {
                name,
                object: NewObject::Path(path),
                transform: xform,
                parent: None,
            });
        }
        let placed_count = items.len();
        if let OpResult::Done(ids) = self.session.exec(AddObjectsBatch { items }) {
            self.session.select_set(ids);
            self.show_toast(
                SnackbarKind::Info,
                format!("Placed {placed_count} outline path(s)"),
                cx,
            );
            cx.notify();
        } else {
            self.show_toast(SnackbarKind::Error, "Failed to place outlines", cx);
        }
    }

    pub(crate) fn place_svg_from_node(
        &mut self,
        node_id: ObjectId,
        connect: bool,
        cx: &mut Context<Self>,
    ) {
        let split_by_color = match self.session.document().object_payload(node_id) {
            Some(Payload::Node(node)) => match node.params {
                NodeParams::CreateOutline { split_by_color } => split_by_color,
                _ => return,
            },
            _ => return,
        };
        let Some((_, src_text)) = self.session.document().connected_text_source(node_id) else {
            self.show_toast(SnackbarKind::Warning, "Connect a Text source first", cx);
            return;
        };

        let fonts = super::rasterize::collect_bundled_fonts(cx);
        let imported = match text_to_vector_local_with_options(
            &src_text,
            UI_FONT_FAMILY,
            fonts,
            split_by_color,
            true,
        ) {
            Ok(imported) => imported,
            Err(err) => {
                self.show_toast(SnackbarKind::Warning, err, cx);
                return;
            }
        };
        if imported.items.is_empty() {
            self.show_toast(SnackbarKind::Warning, "No outlineable glyphs found", cx);
            return;
        }

        let svg_pairs: Vec<(duckx_core::VectorPath, Transform2D)> = imported
            .items
            .iter()
            .map(|(_, path, xform)| (path.clone(), *xform))
            .collect();
        let out = vector_paths_to_svg_output(&svg_pairs);
        let width = out.width.abs().max(1.0);
        let height = out.height.abs().max(1.0);
        let (base_x, base_y) = self
            .session
            .document()
            .world_aabb(node_id)
            .map(|aabb| (aabb.max.x + 32.0, aabb.min.y))
            .unwrap_or((0.0, 0.0));

        if let OpResult::Done(svg_id) = self.session.exec(AddObject {
            name: "Text Outline".to_string(),
            object: NewObject::Svg {
                width,
                height,
                color: Rgba::new(1.0, 1.0, 1.0, 1.0),
                preserve_colors: true,
                bytes: out.svg.into_bytes(),
            },
            transform: Transform2D {
                translation: Vec2::new(base_x, base_y),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            if connect {
                let _ = self.session.exec(ConnectSockets {
                    from_object: node_id,
                    from_socket: SocketKey::PATH,
                    to_object: svg_id,
                    to_socket: SocketKey::PATH,
                });
            }
            self.session.select_only(svg_id);
            self.show_toast(
                SnackbarKind::Info,
                if connect {
                    "Placed and connected SVG object"
                } else {
                    "Placed SVG object"
                },
                cx,
            );
            cx.notify();
        } else {
            self.show_toast(SnackbarKind::Error, "Failed to place SVG object", cx);
        }
    }

    pub(crate) fn text_create_outline_item(&self, cx: &mut Context<Self>) -> ObjectBarButton {
        let view = cx.entity();
        ObjectBarItem::icon_button("text-create-outline", "vector-bezier")
            .tooltip("Create Outline")
            .tooltip_description("Convert text glyphs into editable vector paths")
            .on_click(move |_, cx| {
                view.update(cx, |this, cx| this.convert_selected_text_to_paths(cx));
            })
    }
}
