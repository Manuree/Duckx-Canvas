//! Create Outline: convert selected Text objects into editable glyph paths.

use super::*;

use duckx_core::{
    AddObject, AddObjectsBatch, ConvertTextToPaths, NewObject, NodeParams, ObjectId, OpResult,
    Payload, TextPathReplacement, Vec2,
};
use duckx_render::{text_to_vector_in_world, text_to_vector_local_opts};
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
            match text_to_vector_in_world(&text, transform, UI_FONT_FAMILY, fonts) {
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

        match self.session.exec(ConvertTextToPaths { replacements }) {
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
        let imported =
            match text_to_vector_local_opts(&src_text, UI_FONT_FAMILY, fonts, split_by_color) {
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
            let _ = self.session.select_set(ids);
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
