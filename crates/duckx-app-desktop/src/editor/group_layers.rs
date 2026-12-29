//! Group Layers floating tree modal and Group Isolation breadcrumb bar.

use std::collections::HashSet;

use duckx_core::{
    Document, EnsureGroupInterface, ObjectId, Payload, RenameObject, Session, clip_mask_id,
    edit_scope_chain, group_ancestors, group_members, is_clip_group, is_group, is_node_group,
};
use gpui::{
    AnyElement, Context, FocusHandle, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Pixels, ScrollHandle, SharedString, Size, StatefulInteractiveElement, Styled, Window, div,
    point, px, size,
};
use gpui_duckx::{
    Button, Column, Density, Elevation, Frame, FrameTier, Icon, Modal, ModalGeometry, Row,
    SurfaceKind, Text as UiText, TextInput, Theme, Tooltip, chrome_layout, to_hsla,
};

use super::{Editor, object_key};

pub(crate) struct GroupLayersState {
    pub(crate) open: bool,
    pub(crate) geometry: Option<ModalGeometry>,
    pub(crate) scroll: ScrollHandle,
    pub(crate) expanded: HashSet<ObjectId>,
    pub(crate) rename_target: Option<ObjectId>,
    pub(crate) rename_draft: String,
    pub(crate) rename_focus: FocusHandle,
}

impl GroupLayersState {
    pub(crate) fn new(rename_focus: FocusHandle) -> Self {
        Self {
            open: false,
            geometry: None,
            scroll: ScrollHandle::new(),
            expanded: HashSet::new(),
            rename_target: None,
            rename_draft: String::new(),
            rename_focus,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.open = false;
        self.expanded.clear();
        self.rename_target = None;
        self.rename_draft.clear();
    }

    pub(crate) fn close_popovers(&mut self) {
        self.rename_target = None;
        self.rename_draft.clear();
    }
}

pub(crate) fn is_bar_renamable_object(document: &Document, id: ObjectId) -> bool {
    matches!(
        document.object_payload_ref(id),
        Some(Payload::Group(_) | Payload::Image(_) | Payload::AnimatedImage(_))
    )
}

pub(crate) fn apply_object_bar_rename(session: &mut Session, id: ObjectId, draft: &str) -> bool {
    if !is_bar_renamable_object(session.document(), id) {
        return false;
    }
    let trimmed = draft.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some(current) = session.document().object(id).map(|o| o.name()) else {
        return false;
    };
    if trimmed == current {
        return false;
    }
    session
        .exec(RenameObject {
            id,
            name: trimmed.to_string(),
        })
        .is_done()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LayerTreeRow {
    pub(crate) id: ObjectId,
    pub(crate) depth: usize,
    pub(crate) is_group: bool,
    pub(crate) is_clip_group: bool,
    pub(crate) is_clip_mask: bool,
    pub(crate) expanded: bool,
    pub(crate) member_count: usize,
    pub(crate) icon: &'static str,
    pub(crate) label: String,
    pub(crate) trailing: String,
    pub(crate) in_isolated_scope: bool,
}

pub(crate) fn layer_display_label(document: &Document, id: ObjectId) -> String {
    let Some(object) = document.object(id) else {
        return "Object".to_string();
    };
    let name = object.name().trim();
    if !name.is_empty() {
        return name.to_string();
    }
    match document.object_payload_ref(id) {
        Some(Payload::Group(g)) if g.clip => "Clip Group".to_string(),
        Some(Payload::Group(_)) => "Group".to_string(),
        Some(Payload::Path(_)) => "Path".to_string(),
        Some(Payload::Image(_)) => "Image".to_string(),
        Some(Payload::AnimatedImage(_)) => "Animation".to_string(),
        Some(Payload::Svg(_)) => "SVG".to_string(),
        Some(Payload::Text(_)) => "Text".to_string(),
        Some(Payload::Draw(_)) => "Draw".to_string(),
        Some(Payload::Line(l)) if l.arrow_start || l.arrow_end => "Arrow".to_string(),
        Some(Payload::Line(_)) => "Line".to_string(),
        Some(Payload::CodeBlock(_)) => "Code".to_string(),
        Some(Payload::Markdown(_)) => "Markdown".to_string(),
        Some(Payload::Bookmark(_)) => "Bookmark".to_string(),
        Some(Payload::ColorPalette(_)) => "Color Palette".to_string(),
        Some(Payload::PluginObject(obj)) => obj.display_title().to_string(),
        Some(Payload::TodoList(_)) => "Todo List".to_string(),
        Some(Payload::ScheduledTasks(_)) => "Scheduled Tasks".to_string(),
        Some(Payload::AsciiArtboard(_)) => "Ascii Artboard".to_string(),
        Some(Payload::ComicGrid(_)) => "Comic Grid".to_string(),
        Some(Payload::CopyFiles(_)) => "Copy Files".to_string(),
        Some(Payload::Frame(_)) => "Container".to_string(),
        Some(Payload::Node(n)) => n.kind().default_title().to_string(),
        Some(Payload::Flow(_)) => "Flow".to_string(),
        Some(Payload::Placeholder(_)) => "Damaged object".to_string(),
        None => "Object".to_string(),
    }
}

fn layer_icon(document: &Document, id: ObjectId, is_mask: bool) -> &'static str {
    if is_mask {
        return "mask";
    }
    match document.object_payload_ref(id) {
        Some(Payload::Group(g)) if g.clip => "mask",
        Some(Payload::Group(_)) => "folders",
        Some(Payload::Image(_)) => "photo",
        Some(Payload::AnimatedImage(_)) => "gif",
        Some(Payload::Path(_)) => "polygon",
        Some(Payload::Svg(_)) => "vector",
        Some(Payload::Text(_)) => "typography",
        Some(Payload::Line(_)) => "line",
        Some(Payload::Draw(_)) => "pencil",
        Some(Payload::CodeBlock(_)) => "code",
        Some(Payload::Markdown(_)) => "markdown",
        Some(Payload::Bookmark(_)) => "bookmark",
        Some(Payload::ColorPalette(_)) => "palette",
        Some(Payload::PluginObject(_)) => "puzzle",
        Some(Payload::TodoList(_)) => "checklist",
        Some(Payload::ScheduledTasks(_)) => "calendar",
        Some(Payload::AsciiArtboard(_)) => "terminal-2",
        Some(Payload::ComicGrid(_)) => "layout-grid",
        Some(Payload::CopyFiles(_)) => "files",
        Some(Payload::Frame(_)) => "package",
        Some(Payload::Node(_)) => "topology-star-3",
        Some(Payload::Flow(_)) => "sitemap",
        Some(Payload::Placeholder(_)) => "alert-triangle",
        None => "box",
    }
}

/// Builds visible tree rows front-to-back, descending into expanded Groups.
pub(crate) fn build_layer_tree_rows(
    document: &Document,
    expanded: &HashSet<ObjectId>,
    isolated: Option<ObjectId>,
) -> Vec<LayerTreeRow> {
    let mut rows = Vec::new();
    let mut visited = HashSet::new();
    let top_level: Vec<ObjectId> = document
        .stack_order()
        .into_iter()
        .rev()
        .filter(|&id| {
            document
                .object(id)
                .and_then(|o| o.parent())
                .is_none_or(|parent| !is_group(document, parent))
        })
        .collect();

    for id in top_level {
        append_layer_row(
            document,
            id,
            0,
            false,
            expanded,
            isolated,
            &mut visited,
            &mut rows,
        );
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn append_layer_row(
    document: &Document,
    id: ObjectId,
    depth: usize,
    is_clip_mask: bool,
    expanded: &HashSet<ObjectId>,
    isolated: Option<ObjectId>,
    visited: &mut HashSet<ObjectId>,
    out: &mut Vec<LayerTreeRow>,
) {
    if !visited.insert(id) || document.object(id).is_none() {
        return;
    }
    let group = is_group(document, id);
    let clip_group = is_clip_group(document, id);
    let members = if group {
        group_members(document, id)
    } else {
        Vec::new()
    };
    let is_expanded = group && expanded.contains(&id);
    let trailing = if group {
        format!("{}", members.len())
    } else if is_clip_mask {
        "Mask".to_string()
    } else {
        String::new()
    };
    let in_isolated_scope = isolated == Some(id);
    out.push(LayerTreeRow {
        id,
        depth,
        is_group: group,
        is_clip_group: clip_group,
        is_clip_mask,
        expanded: is_expanded,
        member_count: members.len(),
        icon: layer_icon(document, id, is_clip_mask),
        label: layer_display_label(document, id),
        trailing,
        in_isolated_scope,
    });

    if is_expanded {
        let mask_id = if clip_group {
            clip_mask_id(document, id)
        } else {
            None
        };
        for child_id in members.into_iter().rev() {
            append_layer_row(
                document,
                child_id,
                depth + 1,
                mask_id == Some(child_id),
                expanded,
                isolated,
                visited,
                out,
            );
        }
    }
}

impl Editor {
    fn expand_group_and_ancestors(&mut self, group_id: ObjectId) {
        let doc = self.session.document();
        for ancestor in group_ancestors(doc, group_id) {
            self.group_layers.expanded.insert(ancestor);
        }
        if is_group(doc, group_id) {
            self.group_layers.expanded.insert(group_id);
        }
    }

    pub(crate) fn open_group_layers(
        &mut self,
        focus_group: Option<ObjectId>,
        cx: &mut Context<Self>,
    ) {
        self.group_layers.open = true;
        if let Some(target) = focus_group.or_else(|| self.session.isolated_group()) {
            self.expand_group_and_ancestors(target);
        } else if let Some(active) = self.session.selection().active() {
            for ancestor in group_ancestors(self.session.document(), active) {
                self.group_layers.expanded.insert(ancestor);
            }
            if is_group(self.session.document(), active) {
                self.group_layers.expanded.insert(active);
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_group_layers(
        &mut self,
        focus_group: Option<ObjectId>,
        cx: &mut Context<Self>,
    ) {
        if self.group_layers.open {
            self.group_layers.open = false;
            cx.notify();
        } else {
            self.open_group_layers(focus_group, cx);
        }
    }

    pub(crate) fn begin_object_bar_name_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        if !is_bar_renamable_object(self.session.document(), id) {
            return;
        }
        if self.session.selection().len() != 1 || self.session.selection().active() != Some(id) {
            self.session.select_only(id);
        }
        if matches!(
            self.session.document().object_payload_ref(id),
            Some(Payload::Image(_) | Payload::AnimatedImage(_))
        ) {
            self.chrome.assets_open = true;
        }
        self.close_transient_popovers();
        self.group_layers.rename_draft = self
            .session
            .document()
            .object(id)
            .map(|o| o.name().to_string())
            .unwrap_or_default();
        self.group_layers.rename_target = Some(id);
        let focus = self.group_layers.rename_focus.clone();
        window.defer(cx, move |window, cx| {
            focus.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn commit_object_bar_rename(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        refocus_canvas: bool,
    ) {
        let Some(id) = self.group_layers.rename_target.take() else {
            return;
        };
        let draft = std::mem::take(&mut self.group_layers.rename_draft);
        apply_object_bar_rename(&mut self.session, id, &draft);
        if refocus_canvas {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn cancel_object_bar_rename(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.group_layers.rename_target.take().is_some() {
            self.group_layers.rename_draft.clear();
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn object_info_name_editor(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = self.session.context().selection().active()?;
        let payload = self.session.document().object_payload_ref(id)?;
        let placeholder = match payload {
            Payload::Image(_) => "Image",
            Payload::AnimatedImage(_) => "Animation",
            _ => return None,
        };
        let editing = self.group_layers.rename_target == Some(id);
        let view = cx.entity();
        if editing {
            let draft = self.group_layers.rename_draft.clone();
            let focus = self.group_layers.rename_focus.clone();
            Some(
                TextInput::new(
                    SharedString::from(format!("object-info-name-input-{}", id.index())),
                    draft,
                )
                .placeholder(placeholder)
                .compact()
                .focus_handle(focus)
                .select_all_on_focus(true)
                .on_change({
                    let view = view.clone();
                    move |next, _, cx| {
                        view.update(cx, |this, cx| {
                            this.group_layers.rename_draft = next;
                            cx.notify();
                        });
                    }
                })
                .on_submit({
                    let view = view.clone();
                    move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.commit_object_bar_rename(window, cx, true);
                        });
                    }
                })
                .on_blur({
                    let view = view.clone();
                    move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.commit_object_bar_rename(window, cx, false);
                        });
                    }
                })
                .on_escape(move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.cancel_object_bar_rename(window, cx);
                    });
                })
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
            )
        } else {
            let display_name = layer_display_label(self.session.document(), id);
            let hover_bg = to_hsla(theme.button_hover_bg());
            let tip_theme = theme.clone();
            let sizes = theme.control_sizes(density);
            Some(
                div()
                    .id(SharedString::from(format!("object-info-name-{}", id.index())))
                    .w_full()
                    .min_w_0()
                    .h(px(sizes.button_sm))
                    .px(px(sizes.inset_x_compact))
                    .flex()
                    .flex_row()
                    .items_center()
                    .overflow_hidden()
                    .rounded(px(theme.frame.radius(FrameTier::Small)))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        view.update(cx, |this, cx| {
                            this.begin_object_bar_name_edit(id, window, cx);
                        });
                    })
                    .tooltip(move |_, cx| {
                        Tooltip::new("Rename image")
                            .description("F2")
                            .theme(tip_theme.clone())
                            .density(density)
                            .into_view(cx)
                    })
                    .child(
                        UiText::new(display_name)
                            .xs()
                            .primary()
                            .truncate()
                            .theme(theme.clone()),
                    )
                    .into_any_element(),
            )
        }
    }

    pub(crate) fn enter_group_level(
        &mut self,
        group_id: ObjectId,
        select_leaf_hint: Option<ObjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_cancel();
        }
        self.drag = None;
        if is_node_group(self.session.document(), group_id) {
            let _ = self.session.exec(EnsureGroupInterface { id: group_id });
        }
        if !self.session.enter_group(group_id) {
            return;
        }
        self.expand_group_and_ancestors(group_id);
        if let Some(raw) = select_leaf_hint
            && let Some(resolved) =
                duckx_core::resolve_in_scope(self.session.document(), raw, Some(group_id))
        {
            self.session.select_only(resolved);
        }
        self.close_transient_popovers();
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn exit_group_level(&mut self, cx: &mut Context<Self>) {
        if self.session.exit_group_level() {
            self.close_transient_popovers();
            cx.notify();
        }
    }

    pub(crate) fn exit_group_isolation(&mut self, cx: &mut Context<Self>) {
        if self.session.exit_group_isolation() {
            self.close_transient_popovers();
            cx.notify();
        }
    }

    pub(crate) fn select_layer_row(
        &mut self,
        id: ObjectId,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let doc = self.session.document();
        if doc.object(id).is_none() {
            return;
        }
        if is_group(doc, id) {
            self.enter_group_level(id, None, window, cx);
            return;
        }
        let parent_group = doc
            .object(id)
            .and_then(|o| o.parent())
            .filter(|&p| is_group(doc, p));
        if let Some(pg) = parent_group {
            if self.session.isolated_group() != Some(pg) {
                self.session.enter_group(pg);
                self.expand_group_and_ancestors(pg);
                self.session.select_only(id);
            } else if shift {
                self.session.select_toggle(id);
            } else {
                self.session.select_only(id);
            }
        } else {
            if self.session.isolated_group().is_some() {
                self.session.exit_group_isolation();
            }
            if shift {
                self.session.select_toggle(id);
            } else {
                self.session.select_only(id);
            }
        }
        self.close_transient_popovers();
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn group_layers_overlay(
        &self,
        viewport: Size<Pixels>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.group_layers.open {
            return None;
        }
        let doc = self.session.document();
        let isolated = self.session.isolated_group();
        let geometry = self.group_layers.geometry.unwrap_or_else(|| {
            initial_group_layers_geometry(viewport, density, self.chrome.assets_open)
        });
        let view = cx.entity();

        let mut breadcrumb_row = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .row()
            .fill_width()
            .align_center()
            .theme(theme.clone())
            .density(density)
            .child(
                Button::new("Canvas")
                    .id("group-layers-crumb-canvas")
                    .small()
                    .ghost()
                    .selected(isolated.is_none())
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.exit_group_isolation(cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );

        if let Some(active_group) = isolated {
            for gid in edit_scope_chain(doc, active_group) {
                let is_current = gid == active_group;
                let label = layer_display_label(doc, gid);
                breadcrumb_row = breadcrumb_row
                    .child(
                        Icon::new("chevron-right")
                            .size(px(12.0))
                            .color(theme.text.muted)
                            .theme(theme.clone()),
                    )
                    .child(
                        Button::new(label)
                            .id(SharedString::from(format!(
                                "group-layers-crumb-{}",
                                object_key(gid)
                            )))
                            .small()
                            .ghost()
                            .selected(is_current)
                            .on_click({
                                let view = view.clone();
                                move |window, cx| {
                                    view.update(cx, |this, cx| {
                                        this.enter_group_level(gid, None, window, cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    );
            }
        }

        let rows_data = build_layer_tree_rows(doc, &self.group_layers.expanded, isolated);
        let mut tree_col = Frame::medium()
            .transparent()
            .fill_width()
            .theme(theme.clone())
            .density(density);

        if rows_data.is_empty() {
            tree_col = tree_col.child(
                Row::new()
                    .fill()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Button::new("No objects on canvas")
                            .id("group-layers-empty")
                            .small()
                            .ghost()
                            .disabled(true)
                            .fill()
                            .theme(theme.clone())
                            .density(density),
                    ),
            );
        } else {
            let button_sm = px(density.sizes().button_sm);
            for row in rows_data {
                let row_id = row.id;
                let indent = px(row.depth as f32 * 14.0);
                let is_selected =
                    self.session.selection().contains(row_id) || row.in_isolated_scope;

                let mut line = Row::new()
                    .fill()
                    .align_center(true)
                    .theme(theme.clone())
                    .density(density);
                if row.depth > 0 {
                    line = line.child(div().w(indent).flex_shrink_0());
                }
                if row.is_group {
                    let chevron = if row.expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    };
                    line = line.child(
                        Button::icon_square(chevron)
                            .id(SharedString::from(format!(
                                "group-layer-toggle-{}",
                                object_key(row_id)
                            )))
                            .small()
                            .ghost()
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        if !this.group_layers.expanded.remove(&row_id) {
                                            this.group_layers.expanded.insert(row_id);
                                        }
                                        cx.notify();
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    );
                } else {
                    line = line.child(div().w(button_sm).flex_shrink_0());
                }

                line = line.child(
                    Button::list_row(row.label, row.trailing)
                        .id(SharedString::from(format!(
                            "group-layer-row-{}",
                            object_key(row_id)
                        )))
                        .small()
                        .ghost()
                        .fill()
                        .icon(row.icon)
                        .selected(is_selected)
                        .on_click({
                            let view = view.clone();
                            move |window, cx| {
                                let shift = window.modifiers().shift;
                                view.update(cx, |this, cx| {
                                    this.select_layer_row(row_id, shift, window, cx);
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                );
                tree_col = tree_col.child(line);
            }
        }

        let scroll_max_h = (geometry.size.height - px(110.0)).max(px(140.0));
        let scroll_body = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .max_h(scroll_max_h)
            .overflow_hidden()
            .child(
                div()
                    .id("group-layers-scroll")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .max_h(scroll_max_h)
                    .overflow_y_scroll()
                    .track_scroll(&self.group_layers.scroll)
                    .on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    })
                    .child(tree_col),
            )
            .child(
                gpui_duckx::ScrollEdgeFade::vertical(&self.group_layers.scroll)
                    .surface(gpui_duckx::SurfaceKind::Modal)
                    .theme(theme.clone())
                    .density(density),
            );

        let body = Column::new()
            .fill()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(breadcrumb_row)
            .child(scroll_body);

        Some(
            Modal::new("Layers")
                .id("group-layers-modal")
                .icon("stack-2")
                .floating(geometry)
                .resizable(true)
                .on_geometry_change({
                    let view = view.clone();
                    move |geometry, _, cx| {
                        view.update(cx, |this, cx| {
                            this.group_layers.geometry = Some(geometry);
                            cx.notify();
                        });
                    }
                })
                .on_close({
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.group_layers.open = false;
                            cx.notify();
                        });
                    }
                })
                .child(body)
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }

    pub(crate) fn group_isolation_bar_layer(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let active_group = self.session.isolated_group()?;
        let doc = self.session.document();
        let chain = edit_scope_chain(doc, active_group);
        if chain.is_empty() {
            return None;
        }
        let view = cx.entity();
        let mut island = Frame::medium()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .bordered(true)
            .row()
            .align_center()
            .theme(theme.clone())
            .density(density)
            .child(
                Button::new("Canvas")
                    .id("group-iso-canvas")
                    .small()
                    .ghost()
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.exit_group_isolation(cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );

        for gid in chain {
            let is_current = gid == active_group;
            island = island
                .child(
                    Icon::new("chevron-right")
                        .size(px(12.0))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                )
                .child(
                    Button::new(layer_display_label(doc, gid))
                        .id(SharedString::from(format!(
                            "group-iso-crumb-{}",
                            object_key(gid)
                        )))
                        .small()
                        .ghost()
                        .selected(is_current)
                        .on_click({
                            let view = view.clone();
                            move |window, cx| {
                                view.update(cx, |this, cx| {
                                    this.enter_group_level(gid, None, window, cx);
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                );
        }

        if is_node_group(doc, active_group) {
            let interface_open = self.node_group_ui.open_group == Some(active_group);
            island = island.child(
                Button::icon_square("adjustments")
                    .id("group-iso-interface")
                    .small()
                    .ghost()
                    .selected(interface_open)
                    .tooltip("Group Interface")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if this.node_group_ui.open_group == Some(active_group) {
                                    this.close_node_group_editor(cx);
                                } else {
                                    this.open_node_group_editor(active_group, cx);
                                }
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );
        }

        island = island
            .child(
                Button::icon_square("stack-2")
                    .id("group-iso-layers")
                    .small()
                    .ghost()
                    .selected(self.group_layers.open)
                    .tooltip("Layers")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.toggle_group_layers(Some(active_group), cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Button::close()
                    .id("group-iso-exit")
                    .small()
                    .tooltip("Exit group")
                    .tooltip_shortcut("Esc")
                    .on_click(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.exit_group_level(cx);
                        });
                    })
                    .theme(theme.clone())
                    .density(density),
            );

        let top_offset = if self.has_docked_object_bar() {
            px(chrome_layout::title_bar_height()
                + chrome_layout::CHROME_GAP
                + density.sizes().button_lg
                + theme.frame.padding(gpui_duckx::FrameTier::Medium) * 2.0
                + chrome_layout::CHROME_GAP)
        } else {
            px(chrome_layout::title_bar_height() + chrome_layout::CHROME_GAP)
        };

        Some(
            div()
                .absolute()
                .top(top_offset)
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(island),
                )
                .into_any_element(),
        )
    }
}

fn initial_group_layers_geometry(
    viewport: Size<Pixels>,
    density: Density,
    assets_open: bool,
) -> ModalGeometry {
    let preferred = size(px(280.0), px(420.0));
    let min_size = size(px(220.0), px(220.0));
    let pad = px(chrome_layout::CHROME_GAP);
    let right_inset = if assets_open {
        px(chrome_layout::ASSETS_PANEL_WIDTH) + pad
    } else {
        pad + px(density.sizes().button_sm) + pad
    };
    let min_w = min_size.width.max(px(1.0));
    let min_h = min_size.height.max(px(1.0));
    let max_w = (viewport.width - right_inset - pad).max(min_w);
    let max_h = (viewport.height - pad * 2.0).max(min_h);
    let modal_size = size(
        preferred.width.clamp(min_w, max_w),
        preferred.height.clamp(min_h, max_h),
    );
    let position = point(
        (viewport.width - modal_size.width - right_inset).max(px(0.0)),
        ((viewport.height - modal_size.height) * 0.5).max(px(0.0)),
    );
    ModalGeometry::new(position, modal_size).min_size(size(min_w, min_h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{
        AddObject, GroupObjects, MakeClippingMask, NewObject, OpResult, Session, Transform2D, Vec2,
        VectorPath,
    };

    #[test]
    fn build_layer_tree_rows_respects_front_to_back_and_expand_state() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(a) = session.exec(AddObject {
            name: "Mask".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add mask");
        };
        let OpResult::Done(b) = session.exec(AddObject {
            name: "Box".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add box");
        };
        let OpResult::Done(c) = session.exec(AddObject {
            name: "Top".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add top");
        };

        let OpResult::Done(clip) = session.exec(MakeClippingMask { ids: vec![a, b] }) else {
            panic!("make clip");
        };
        let OpResult::Done(outer) = session.exec(GroupObjects { ids: vec![clip, c] }) else {
            panic!("group outer");
        };

        let mut expanded = HashSet::new();
        let collapsed = build_layer_tree_rows(session.document(), &expanded, None);
        assert_eq!(collapsed.len(), 1);
        assert_eq!(collapsed[0].id, outer);
        assert_eq!(collapsed[0].depth, 0);
        assert!(collapsed[0].is_group);
        assert_eq!(collapsed[0].member_count, 2);

        expanded.insert(outer);
        expanded.insert(clip);
        let rows = build_layer_tree_rows(session.document(), &expanded, Some(clip));
        assert_eq!(
            rows.iter()
                .map(|r| (r.id, r.depth, r.is_clip_mask, r.in_isolated_scope))
                .collect::<Vec<_>>(),
            vec![
                (outer, 0, false, false),
                (clip, 1, false, true),
                (b, 2, true, false),
                (a, 2, false, false),
                (c, 1, false, false),
            ]
        );
    }

    #[test]
    fn apply_object_bar_rename_supports_groups_and_images() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(a) = session.exec(AddObject {
            name: "A".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add a");
        };
        let OpResult::Done(b) = session.exec(AddObject {
            name: "B".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add b");
        };
        let OpResult::Done(group_id) = session.exec(GroupObjects { ids: vec![a, b] }) else {
            panic!("group");
        };
        assert_eq!(layer_display_label(session.document(), group_id), "Group");
        let len_before = session.history().len();

        assert!(apply_object_bar_rename(
            &mut session,
            group_id,
            "  Header Card  "
        ));
        assert_eq!(
            layer_display_label(session.document(), group_id),
            "Header Card"
        );
        assert_eq!(session.history().len(), len_before + 1);

        assert!(!apply_object_bar_rename(&mut session, group_id, "Header Card"));
        assert!(!apply_object_bar_rename(&mut session, group_id, "   "));
        assert_eq!(session.history().len(), len_before + 1);

        assert!(session.undo());
        assert_eq!(layer_display_label(session.document(), group_id), "Group");

        let OpResult::Done(img_id) = session.exec(AddObject {
            name: "IMG_001.png".into(),
            object: NewObject::Image {
                width: 64.0,
                height: 64.0,
                bytes: vec![1, 2, 3, 4],
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        let img_len = session.history().len();
        assert!(apply_object_bar_rename(&mut session, img_id, "  Hero Banner  "));
        assert_eq!(
            layer_display_label(session.document(), img_id),
            "Hero Banner"
        );
        assert_eq!(
            duckx_core::format_object_reference("board.duckx", session.document(), img_id)
                .as_deref(),
            Some("board.duckx/Hero Banner")
        );
        assert!(!apply_object_bar_rename(&mut session, img_id, "Hero Banner"));
        assert!(!apply_object_bar_rename(&mut session, img_id, ""));
        assert_eq!(session.history().len(), img_len + 1);
        assert!(session.undo());
        assert_eq!(
            layer_display_label(session.document(), img_id),
            "IMG_001.png"
        );
    }
}
