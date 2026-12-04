//! Create Outline: convert selected Text objects into editable glyph paths.

use super::*;

use duckx_core::{ConvertTextToPaths, OpResult, Payload, TextPathReplacement};
use duckx_render::text_to_vector_in_world;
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
