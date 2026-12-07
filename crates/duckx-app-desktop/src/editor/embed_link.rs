//! Embedded hyperlink UI: ObjectBar URL editor popover and canvas hover "Go to link" badge.

use super::*;
use crate::project::project_visual_bounds;
use gpui_duckx::{ObjectBarItem, ObjectBarPopover, PopoverPlacement, Row, TextInput};

const EMBED_LINK_POPOVER_WIDTH: f32 = 320.0;
const MIN_BADGE_EXTRA_WIDTH: f32 = 16.0;

/// Transient UI state for editing embedded object URLs and hovering link badges.
pub(crate) struct EmbedLinkUiState {
    pub(crate) open_for: Option<ObjectId>,
    pub(crate) draft: String,
    pub(crate) input_focus: FocusHandle,
    pub(crate) hovered_object: Option<ObjectId>,
    pub(crate) badge_hovered: bool,
}

impl EmbedLinkUiState {
    pub(crate) fn new(input_focus: FocusHandle) -> Self {
        Self {
            open_for: None,
            draft: String::new(),
            input_focus,
            hovered_object: None,
            badge_hovered: false,
        }
    }

    pub(crate) fn close_popovers(&mut self) {
        self.open_for = None;
        self.draft.clear();
    }

    pub(crate) fn reset(&mut self) {
        self.close_popovers();
        self.hovered_object = None;
        self.badge_hovered = false;
    }
}

impl Editor {
    fn object_embedded_url(&self, id: ObjectId) -> Option<String> {
        self.session
            .document()
            .object_payload(id)
            .and_then(|payload| payload.url().map(str::to_string))
    }

    pub(crate) fn open_embed_link_popover(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(payload) = self.session.document().object_payload(id) else {
            return;
        };
        if !payload.supports_url() {
            return;
        }
        self.close_transient_popovers();
        self.embed_link.open_for = Some(id);
        self.embed_link.draft = payload.url().unwrap_or_default().to_string();
        let focus = self.embed_link.input_focus.clone();
        window.defer(cx, move |window, cx| {
            focus.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn commit_embed_link_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.embed_link.open_for.take() else {
            return;
        };
        let draft = std::mem::take(&mut self.embed_link.draft);
        let _ = self.session.exec(SetObjectUrl {
            id,
            url: Some(draft),
        });
        if self.embed_link.hovered_object == Some(id) && self.object_embedded_url(id).is_none() {
            self.embed_link.hovered_object = None;
            self.embed_link.badge_hovered = false;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn cancel_embed_link_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.embed_link.open_for.take().is_some() {
            self.embed_link.draft.clear();
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn clear_object_url(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.session.exec(SetObjectUrl { id, url: None });
        self.embed_link.close_popovers();
        if self.embed_link.hovered_object == Some(id) {
            self.embed_link.hovered_object = None;
            self.embed_link.badge_hovered = false;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn open_embedded_url(&mut self, raw_url: &str, cx: &mut Context<Self>) {
        let url = duckx_core::normalize_open_url(raw_url);
        if !url.is_empty() {
            cx.open_url(&url);
        }
    }

    /// Builds the `Embed link` / `Edit link` popover button for [`ObjectBar`].
    pub(crate) fn embed_link_item(&self, id: ObjectId, cx: &mut Context<Self>) -> ObjectBarPopover {
        let view = cx.entity();
        let current_url = self.object_embedded_url(id);
        let has_url = current_url.is_some();
        let open = self.embed_link.open_for == Some(id);
        let draft = self.embed_link.draft.clone();
        let input_focus = self.embed_link.input_focus.clone();

        let mut popover =
            ObjectBarItem::popover("embed-link", if has_url { "link-off" } else { "link" })
                .selected(has_url || open)
                .tooltip(if has_url { "Edit link" } else { "Embed link" })
                .tooltip_description(
                    current_url
                        .as_deref()
                        .unwrap_or("Attach a URL to this object"),
                )
                .open(open)
                .placement(PopoverPlacement::BottomLeft)
                .width(px(EMBED_LINK_POPOVER_WIDTH))
                .row()
                .align_center()
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            if this.embed_link.open_for == Some(id) {
                                this.cancel_embed_link_popover(window, cx);
                            } else {
                                this.open_embed_link_popover(id, window, cx);
                            }
                        });
                    }
                })
                .on_close({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            this.cancel_embed_link_popover(window, cx);
                        });
                    }
                });

        popover = popover.content(move |theme, density| {
            let mut row = Row::new()
                .gap_medium()
                .fill()
                .theme(theme.clone())
                .density(density)
                .child(
                    div().flex_1().min_w(px(0.0)).child(
                        TextInput::new("embed-link-input", draft)
                            .icon("link")
                            .placeholder("https://example.com")
                            .compact()
                            .focus_handle(input_focus)
                            .select_all_on_focus(true)
                            .on_change({
                                let view = view.clone();
                                move |next, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.embed_link.draft = next;
                                        cx.notify();
                                    });
                                }
                            })
                            .on_submit({
                                let view = view.clone();
                                move |_, window, cx| {
                                    view.update(cx, |this, cx| {
                                        this.commit_embed_link_popover(window, cx);
                                    });
                                }
                            })
                            .on_escape({
                                let view = view.clone();
                                move |window, cx| {
                                    view.update(cx, |this, cx| {
                                        this.cancel_embed_link_popover(window, cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    ),
                );

            if let Some(url) = current_url {
                row = row
                    .child(
                        Button::icon_square("external-link")
                            .id("embed-link-open")
                            .small()
                            .ghost()
                            .tooltip("Open link")
                            .tooltip_description(url.clone())
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.open_embedded_url(&url, cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        Button::icon_square("trash")
                            .id("embed-link-remove")
                            .small()
                            .ghost()
                            .danger(true)
                            .tooltip("Remove link")
                            .on_click({
                                let view = view.clone();
                                move |window, cx| {
                                    view.update(cx, |this, cx| {
                                        this.clear_object_url(id, window, cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    );
            }

            row = row.child(
                Button::icon_square("check")
                    .id("embed-link-save")
                    .small()
                    .ghost()
                    .tooltip("Save link")
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.commit_embed_link_popover(window, cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );

            row.into_any_element()
        });

        popover
    }

    pub(crate) fn clear_hovered_link_object(&mut self, cx: &mut Context<Self>) {
        if self.embed_link.hovered_object.take().is_some() || self.embed_link.badge_hovered {
            self.embed_link.badge_hovered = false;
            cx.notify();
        }
    }

    pub(crate) fn update_hovered_link_object(
        &mut self,
        pointer: &CanvasPointer,
        cx: &mut Context<Self>,
    ) {
        let tool = self.session.context().tool();
        let active_tool_ok = matches!(tool, ToolKind::Select | ToolKind::Node);
        if self.session.context().mode() != EditorMode::Object
            || !active_tool_ok
            || self.drag.is_some()
            || self.inline_edit.target.is_some()
            || self.session.active_modal().is_some()
            || self.menu.is_some()
            || self.nodes.output_place.is_some()
            || self.is_placing_asset()
        {
            self.clear_hovered_link_object(cx);
            return;
        }

        let hit_id = pointer.hit.as_deref().and_then(parse_object_key);
        let next = if self.embed_link.badge_hovered {
            self.embed_link
                .hovered_object
                .filter(|id| self.object_embedded_url(*id).is_some())
        } else if let Some(id) = hit_id {
            self.object_embedded_url(id).map(|_| id)
        } else if let Some(prev) = self.embed_link.hovered_object
            && self.object_embedded_url(prev).is_some()
            && project_visual_bounds(&self.session, prev)
                .is_some_and(|bounds| bounds.contains(&pointer.position))
        {
            Some(prev)
        } else {
            None
        };

        if next != self.embed_link.hovered_object {
            self.embed_link.hovered_object = next;
            cx.notify();
        }
    }

    /// Stage-local overlay painting the top-right "Go to link" badge on a hovered object.
    pub(crate) fn link_badge_stage_layer(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = self.embed_link.hovered_object?;
        let tool = self.session.context().tool();
        if self.session.context().mode() != EditorMode::Object
            || !matches!(tool, ToolKind::Select | ToolKind::Node)
            || self.drag.is_some()
            || self.session.active_modal().is_some()
            || self.inline_edit.target.is_some()
            || self.menu.is_some()
            || self.embed_link.open_for.is_some()
        {
            return None;
        }
        let url = self.object_embedded_url(id)?;
        let bounds = project_visual_bounds(&self.session, id)?;
        let btn_size = theme.control_sizes(density).button_sm;
        let is_selected = self.session.selection().contains(id);
        let inset = if is_selected {
            chrome_layout::SELECTION_HANDLE
        } else {
            theme.frame.padding(FrameTier::Medium)
        };
        if bounds.size.width < px(btn_size + inset * 2.0 + MIN_BADGE_EXTRA_WIDTH)
            || bounds.size.height < px(btn_size + inset * 2.0)
        {
            return None;
        }

        let left = bounds.origin.x + bounds.size.width - px(btn_size) - px(inset);
        let top = bounds.origin.y + px(inset);
        let view = cx.entity();

        let badge = div()
            .id(("canvas-link-badge-wrap", id.index()))
            .absolute()
            .left(left)
            .top(top)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover({
                let view = view.clone();
                move |hovered, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.embed_link.badge_hovered != *hovered {
                            this.embed_link.badge_hovered = *hovered;
                            if !*hovered {
                                this.embed_link.hovered_object = None;
                            }
                            cx.notify();
                        }
                    });
                }
            })
            .child(
                Button::icon_square("external-link")
                    .id(("canvas-link-go", id.index()))
                    .small()
                    .tooltip("Go to link")
                    .tooltip_description(url.clone())
                    .on_click(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.open_embedded_url(&url, cx);
                        });
                    })
                    .theme(theme.clone())
                    .density(density),
            );

        Some(div().absolute().inset_0().child(badge).into_any_element())
    }
}
