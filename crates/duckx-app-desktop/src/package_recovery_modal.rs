//! Recovery modal shown after opening a damaged `.duckx` package.

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};
use gpui_duckx::{
    Button, Column, Density, Frame, Modal, ModalBackdrop, Row, ScrollEdgeFade, SurfaceKind,
    Text as UiText, Theme,
};

use crate::editor::Editor;

pub(crate) fn package_recovery_modal_overlay(
    editor: &Editor,
    theme: &Theme,
    density: Density,
    cx: &mut Context<Editor>,
) -> Option<AnyElement> {
    if !editor.package_recovery.open {
        return None;
    }
    let view = cx.entity();
    let mut list = Column::new()
        .gap_medium()
        .theme(theme.clone())
        .density(density);
    for (index, row) in editor.package_recovery.rows.iter().enumerate() {
        let click_view = view.clone();
        let place_view = view.clone();
        let skip_view = view.clone();
        let mut item = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .theme(theme.clone())
            .density(density)
            .child(
                UiText::new(row.message.clone())
                    .sm()
                    .theme(theme.clone()),
            );
        if row.object_key.is_some() {
            item = item.child(
                Button::new("Show on canvas")
                    .id(format!("recovery-focus-{index}"))
                    .theme(theme.clone())
                    .density(density)
                    .on_click(move |window, cx| {
                        click_view.update(cx, |this, cx| {
                            this.focus_recovery_row(index, window, cx);
                        });
                    }),
            );
        }
        if row.place_asset {
            item = item.child(
                Row::new()
                    .gap_medium()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Button::new("Place on canvas")
                            .id(format!("recovery-place-{index}"))
                            .primary()
                            .theme(theme.clone())
                            .density(density)
                            .on_click(move |_, cx| {
                                place_view.update(cx, |this, cx| {
                                    this.place_recovery_asset(index, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("Skip")
                            .id(format!("recovery-skip-{index}"))
                            .theme(theme.clone())
                            .density(density)
                            .on_click(move |_, cx| {
                                skip_view.update(cx, |this, cx| {
                                    this.skip_recovery_asset(index, cx);
                                });
                            }),
                    ),
            );
        }
        list = list.child(item);
    }

    let close_view = view.clone();
    let modal = Modal::new("File Recovery")
        .id("package-recovery-modal")
        .icon("alert-triangle")
        .subtitle("This file opened with recovered damage. Save to keep the repaired package.")
        .width(px(520.0))
        .theme(theme.clone())
        .density(density)
        .on_close({
            let view = view.clone();
            move |_, cx| {
                view.update(cx, |this, cx| this.close_package_recovery_modal(cx));
            }
        })
        .child(
            div()
                .relative()
                .w_full()
                .max_h(px(360.0))
                .overflow_hidden()
                .child(
                    div()
                        .id("package-recovery-scroll")
                        .w_full()
                        .max_h(px(360.0))
                        .overflow_y_scroll()
                        .track_scroll(&editor.package_recovery.scroll)
                        .child(list),
                )
                .child(
                    ScrollEdgeFade::vertical(&editor.package_recovery.scroll)
                        .surface(SurfaceKind::Field)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .action(
            Button::new("Close")
                .id("package-recovery-close")
                .primary()
                .theme(theme.clone())
                .density(density)
                .on_click(move |_, cx| {
                    close_view.update(cx, |this, cx| this.close_package_recovery_modal(cx));
                }),
        );

    Some(
        ModalBackdrop::new("package-recovery-backdrop")
            .on_dismiss(move |_, cx| {
                view.update(cx, |this, cx| this.close_package_recovery_modal(cx));
            })
            .theme(theme.clone())
            .child(modal)
            .into_any_element(),
    )
}
