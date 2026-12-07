//! Bottom-left `[W] lock [H]` field for the selected object's frame size.

use duckx_core::{ObjectId, OpResult, SetObjectSize, Vec2};
use gpui::{AnyElement, IntoElement, px};
use gpui_duckx::{Density, FrameTier, NumberInput, TextSize, Theme, VectorInput};

use super::Editor;

const MIN_EXTENT: f32 = 8.0;
const MAX_EXTENT: f32 = 32768.0;

impl Editor {
    /// Dimension field for a single selected object that has a frame size.
    ///
    /// Hidden for an empty selection, a multi-selection, and kinds that are not
    /// a numeric frame (bookmark, line, group).
    pub(crate) fn dimension_control(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let mut selected = self.session.selection().iter();
        let id = selected.next()?;
        if selected.next().is_some() {
            return None;
        }
        let payload = self.session.document().object_payload(id)?;
        let axes = payload.dimension_axes()?;
        let transform = self.session.document().object(id)?.transform();
        let extent = payload.frame_extent(transform.scale);
        let both = axes.width && axes.height;
        let linked = self.dimension_linked && both;

        let label_w = px(theme.typography.size(TextSize::Xs) + theme.frame.gap(FrameTier::Small));
        let field_w = NumberInput::compact_digits_width(4, theme, density) + label_w;
        let gap = theme.frame.gap(FrameTier::Small);
        let button = density.sizes().button_sm;
        let width = field_w * 2.0 + px(button) + px(gap) * 2.0;

        let view = cx.entity();
        let input = VectorInput::vec2(
            "canvas-dimensions",
            [extent.x, extent.y],
            MIN_EXTENT..=MAX_EXTENT,
        )
        .axes(["W", "H"])
        .integer()
        .compact()
        .show_steppers(false)
        .linkable(true)
        .link_between(true)
        .linked(linked)
        .axis_disabled([!axes.width, !axes.height])
        .width(width)
        .on_change_vec2({
            let view = view.clone();
            move |next, _, cx| {
                view.update(cx, |this, cx| {
                    this.apply_dimensions(id, next[0], next[1], cx);
                });
            }
        })
        .on_toggle_link({
            let view = view.clone();
            move |linked, _, cx| {
                view.update(cx, |this, cx| {
                    this.dimension_linked = linked;
                    cx.notify();
                });
            }
        })
        .theme(theme.clone())
        .density(density);

        Some(input.into_any_element())
    }

    fn apply_dimensions(
        &mut self,
        id: ObjectId,
        width: f32,
        height: f32,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(payload) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(axes) = payload.dimension_axes() else {
            return;
        };
        let current = payload.frame_extent(
            self.session
                .document()
                .object(id)
                .map(|object| object.transform().scale)
                .unwrap_or(Vec2::new(1.0, 1.0)),
        );
        let width = if axes.width { width } else { current.x };
        let height = if axes.height { height } else { current.y };
        if matches!(
            self.session.exec(SetObjectSize {
                id,
                width,
                height,
                coalesce: true,
            }),
            OpResult::Done(())
        ) {
            cx.notify();
        }
    }
}
