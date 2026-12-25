//! Floating Blender-style Group Interface modal for configuring [`NodeGroup`] sockets,
//! types, ordering, descriptions, defaults, and numeric constraints.

use duckx_core::{
    Document, GroupPort, GroupPortValue, NodeGroupData, NodeParams, ObjectId, Payload,
    RenameObject, SocketDir, SocketKey, SocketType, nearest_node_group_parent,
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Pixels, ScrollHandle,
    SharedString, Size, StatefulInteractiveElement, Styled, div, point, px, size,
};
use gpui_duckx::{
    Button, ColorPicker, Density, Divider, Dropdown, DropdownOption, Frame, FrameTier, Modal,
    ModalGeometry, NumberInput, Scrollbar, SurfaceKind, Switch, Text as UiText, TextInput, Theme,
    VectorInput, chrome_layout, to_hsla,
};

use super::nodes::socket_type_to_ui;
use super::{Editor, core_rgba, object_key, ui_color};

const LABEL_COL_W: f32 = 80.0;
const SOCKET_LIST_W: f32 = 236.0;
const SCROLLBAR_GUTTER: f32 = 10.0;

#[derive(Default)]
pub(crate) struct NodeGroupUiState {
    pub(crate) open_group: Option<ObjectId>,
    pub(crate) selected_port: Option<SocketKey>,
    pub(crate) geometry: Option<ModalGeometry>,
    pub(crate) list_scroll: ScrollHandle,
    pub(crate) inspector_scroll: ScrollHandle,
}

impl NodeGroupUiState {
    pub(crate) fn reset(&mut self) {
        self.open_group = None;
        self.selected_port = None;
    }

    pub(crate) fn close_popovers(&mut self) {}
}

pub(crate) fn resolve_node_group_target(doc: &Document, id: ObjectId) -> Option<ObjectId> {
    let Payload::Node(node) = doc.object_payload(id)? else {
        return None;
    };
    match &node.params {
        NodeParams::NodeGroup(_) => Some(id),
        NodeParams::GroupInput | NodeParams::GroupOutput => nearest_node_group_parent(doc, id),
        _ => None,
    }
}

fn default_type_for_dir(dir: SocketDir) -> SocketType {
    match dir {
        SocketDir::In => SocketType::Number,
        SocketDir::Out => SocketType::Image,
    }
}

fn initial_node_group_geometry(viewport: Size<Pixels>, assets_open: bool) -> ModalGeometry {
    let preferred = size(px(640.0), px(480.0));
    let min_size = size(px(540.0), px(380.0));
    let pad = px(chrome_layout::CHROME_GAP);
    let right_inset = if assets_open {
        px(chrome_layout::ASSETS_PANEL_WIDTH) + pad
    } else {
        pad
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
        ((viewport.width - modal_size.width) * 0.5).max(pad),
        ((viewport.height - modal_size.height) * 0.5).max(pad),
    );
    ModalGeometry::new(position, modal_size).min_size(size(min_w, min_h))
}

impl Editor {
    pub(crate) fn open_node_group_editor(&mut self, target_id: ObjectId, cx: &mut Context<Self>) {
        let Some(group_id) = resolve_node_group_target(self.session.document(), target_id) else {
            return;
        };
        let first_port = match self.session.document().object_payload(group_id) {
            Some(Payload::Node(node)) => match &node.params {
                NodeParams::NodeGroup(data) => data.ports.first().map(|port| port.key),
                _ => None,
            },
            _ => None,
        };
        self.node_group_ui.open_group = Some(group_id);
        let valid_selected = self.node_group_ui.selected_port.is_some_and(|key| {
            match self.session.document().object_payload(group_id) {
                Some(Payload::Node(node)) => match &node.params {
                    NodeParams::NodeGroup(data) => data.port(key).is_some(),
                    _ => false,
                },
                _ => false,
            }
        });
        if !valid_selected {
            self.node_group_ui.selected_port = first_port;
        }
        cx.notify();
    }

    pub(crate) fn close_node_group_editor(&mut self, cx: &mut Context<Self>) {
        if self.node_group_ui.open_group.take().is_some() {
            self.node_group_ui.selected_port = None;
            cx.notify();
        }
    }

    pub(crate) fn mutate_node_group(
        &mut self,
        group_id: ObjectId,
        coalesce: bool,
        edit: impl FnOnce(&mut NodeGroupData),
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::Node(node)) = self.session.document().object_payload(group_id) else {
            return;
        };
        let NodeParams::NodeGroup(mut data) = node.params else {
            return;
        };
        edit(&mut data);
        let mut params = NodeParams::NodeGroup(data);
        params.sanitize();
        self.set_node_params(group_id, params, coalesce, cx);
    }

    pub(crate) fn add_node_group_port(
        &mut self,
        target_id: ObjectId,
        dir: SocketDir,
        ty: SocketType,
        cx: &mut Context<Self>,
    ) -> Option<SocketKey> {
        let group_id = resolve_node_group_target(self.session.document(), target_id)?;
        let Some(Payload::Node(node)) = self.session.document().object_payload(group_id) else {
            return None;
        };
        let NodeParams::NodeGroup(mut data) = node.params else {
            return None;
        };
        let label = data.next_default_label(dir, ty);
        let key = data.add_custom_port(dir, ty, label)?;
        let mut params = NodeParams::NodeGroup(data);
        params.sanitize();
        self.set_node_params(group_id, params, false, cx);
        self.node_group_ui.selected_port = Some(key);
        cx.notify();
        Some(key)
    }

    pub(crate) fn node_group_editor_overlay(
        &self,
        viewport: Size<Pixels>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let group_id = self.node_group_ui.open_group?;
        let doc = self.session.document();
        let obj = doc.object(group_id)?;
        let Payload::Node(node) = doc.object_payload(group_id)? else {
            return None;
        };
        let NodeParams::NodeGroup(data) = &node.params else {
            return None;
        };
        let group_name = if obj.name().trim().is_empty() {
            node.kind().default_title().to_string()
        } else {
            obj.name().to_string()
        };
        let group_key = object_key(group_id);
        let geometry = self
            .node_group_ui
            .geometry
            .unwrap_or_else(|| initial_node_group_geometry(viewport, self.chrome.assets_open));
        let view = cx.entity();
        let sizes = theme.control_sizes(density);
        let med_gap = theme.frame.gap(FrameTier::Medium);
        let small_gap = theme.frame.gap(FrameTier::Small);

        let selected_key = self
            .node_group_ui
            .selected_port
            .filter(|k| data.port(*k).is_some())
            .or_else(|| data.ports.first().map(|p| p.key));
        let selected_port = selected_key.and_then(|k| data.port(k)).cloned();

        let commit_group_name = {
            let view = view.clone();
            move |next: String, cx: &mut gpui::App| {
                let trimmed = next.trim().to_string();
                if !trimmed.is_empty() {
                    view.update(cx, |this, cx| {
                        let _ = this.session.exec(RenameObject {
                            id: group_id,
                            name: trimmed,
                        });
                        cx.notify();
                    });
                }
            }
        };

        let name_row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(small_gap))
            .child(
                div().w(px(LABEL_COL_W)).flex_shrink_0().child(
                    UiText::new("Group Name")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                ),
            )
            .child(
                div().flex_1().min_w_0().child(
                    TextInput::new(
                        SharedString::from(format!("ng-group-name-{group_key}")),
                        group_name,
                    )
                    .compact()
                    .placeholder("Group name…")
                    .on_submit({
                        let commit = commit_group_name.clone();
                        move |next, _, cx| commit(next, cx)
                    })
                    .on_blur(move |next, _, cx| commit_group_name(next, cx))
                    .theme(theme.clone())
                    .density(density),
                ),
            );

        let inputs: Vec<&GroupPort> = data
            .ports
            .iter()
            .filter(|p| p.dir == SocketDir::In)
            .collect();
        let outputs: Vec<&GroupPort> = data
            .ports
            .iter()
            .filter(|p| p.dir == SocketDir::Out)
            .collect();

        let (sel_is_first, sel_is_last) = selected_port
            .as_ref()
            .map(|sel| {
                let same_dir: Vec<SocketKey> = data
                    .ports
                    .iter()
                    .filter(|p| p.dir == sel.dir)
                    .map(|p| p.key)
                    .collect();
                let pos = same_dir.iter().position(|k| *k == sel.key);
                (
                    pos.is_none_or(|i| i == 0),
                    pos.is_none_or(|i| i + 1 >= same_dir.len()),
                )
            })
            .unwrap_or((true, true));

        let list_toolbar = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(
                Button::new("In")
                    .id(SharedString::from(format!("ng-add-in-{group_key}")))
                    .small()
                    .ghost()
                    .icon("plus")
                    .tooltip("Add Input Socket")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.add_node_group_port(
                                    group_id,
                                    SocketDir::In,
                                    default_type_for_dir(SocketDir::In),
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Button::new("Out")
                    .id(SharedString::from(format!("ng-add-out-{group_key}")))
                    .small()
                    .ghost()
                    .icon("plus")
                    .tooltip("Add Output Socket")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.add_node_group_port(
                                    group_id,
                                    SocketDir::Out,
                                    default_type_for_dir(SocketDir::Out),
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .child(div().flex_1())
            .child(
                Button::icon_square("chevron-up")
                    .id(SharedString::from(format!("ng-sel-up-{group_key}")))
                    .small()
                    .ghost()
                    .disabled(sel_is_first)
                    .tooltip("Move selected socket up")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            let Some(sel) = selected_key else {
                                return;
                            };
                            view.update(cx, |this, cx| {
                                this.mutate_node_group(
                                    group_id,
                                    false,
                                    |data| {
                                        data.move_port(sel, -1);
                                    },
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Button::icon_square("chevron-down")
                    .id(SharedString::from(format!("ng-sel-down-{group_key}")))
                    .small()
                    .ghost()
                    .disabled(sel_is_last)
                    .tooltip("Move selected socket down")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            let Some(sel) = selected_key else {
                                return;
                            };
                            view.update(cx, |this, cx| {
                                this.mutate_node_group(
                                    group_id,
                                    false,
                                    |data| {
                                        data.move_port(sel, 1);
                                    },
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Button::icon_square("trash")
                    .id(SharedString::from(format!("ng-sel-del-{group_key}")))
                    .small()
                    .ghost()
                    .danger(true)
                    .disabled(selected_key.is_none())
                    .tooltip("Remove selected socket")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            let Some(sel) = selected_key else {
                                return;
                            };
                            view.update(cx, |this, cx| {
                                this.mutate_node_group(
                                    group_id,
                                    false,
                                    |data| {
                                        data.remove_port(sel);
                                    },
                                    cx,
                                );
                                if this.node_group_ui.selected_port == Some(sel) {
                                    this.node_group_ui.selected_port = None;
                                }
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );

        let mut list_content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div().px(px(6.0)).py(px(2.0)).child(
                    UiText::new(format!("Inputs ({})", inputs.len()))
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                ),
            );

        if inputs.is_empty() {
            list_content = list_content.child(
                div().px(px(6.0)).py(px(4.0)).child(
                    UiText::new("No inputs")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                ),
            );
        } else {
            for port in &inputs {
                list_content = list_content.child(self.port_list_row(
                    &group_key,
                    port,
                    selected_key == Some(port.key),
                    sizes.button_sm,
                    theme,
                    cx,
                ));
            }
        }

        list_content = list_content.child(
            div().px(px(6.0)).pt(px(8.0)).pb(px(2.0)).child(
                UiText::new(format!("Outputs ({})", outputs.len()))
                    .xs()
                    .semibold()
                    .muted()
                    .theme(theme.clone()),
            ),
        );

        if outputs.is_empty() {
            list_content = list_content.child(
                div().px(px(6.0)).py(px(4.0)).child(
                    UiText::new("No outputs")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                ),
            );
        } else {
            for port in &outputs {
                list_content = list_content.child(self.port_list_row(
                    &group_key,
                    port,
                    selected_key == Some(port.key),
                    sizes.button_sm,
                    theme,
                    cx,
                ));
            }
        }

        let left_panel = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .col()
            .width(px(SOCKET_LIST_W))
            .min_width(px(200.0))
            .fill_height()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .theme(theme.clone())
            .density(density)
            .child(list_toolbar)
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .child(Divider::horizontal().theme(theme.clone())),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("ng-port-list-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.node_group_ui.list_scroll)
                            .on_scroll(|_, window, cx| {
                                cx.stop_propagation();
                                window.refresh();
                            })
                            .pr(px(SCROLLBAR_GUTTER))
                            .child(list_content),
                    )
                    .child(
                        Scrollbar::vertical("ng-port-list-sb", &self.node_group_ui.list_scroll)
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        gpui_duckx::ScrollEdgeFade::vertical(&self.node_group_ui.list_scroll)
                            .surface(SurfaceKind::Field)
                            .theme(theme.clone())
                            .density(density),
                    ),
            );

        let inspector_content = match &selected_port {
            Some(port) => self.port_inspector(group_id, &group_key, port, theme, density, cx),
            None => div()
                .w_full()
                .p(px(4.0))
                .child(
                    UiText::new("Add an input or output socket using the toolbar on the left to configure its name, type, default value, and numeric limits.")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                )
                .into_any_element(),
        };

        let right_panel = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .col()
            .fill_width()
            .fill_height()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("ng-port-inspector-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.node_group_ui.inspector_scroll)
                            .on_scroll(|_, window, cx| {
                                cx.stop_propagation();
                                window.refresh();
                            })
                            .pr(px(SCROLLBAR_GUTTER))
                            .child(inspector_content),
                    )
                    .child(
                        Scrollbar::vertical(
                            "ng-port-inspector-sb",
                            &self.node_group_ui.inspector_scroll,
                        )
                        .theme(theme.clone())
                        .density(density),
                    )
                    .child(
                        gpui_duckx::ScrollEdgeFade::vertical(&self.node_group_ui.inspector_scroll)
                            .surface(SurfaceKind::Field)
                            .theme(theme.clone())
                            .density(density),
                    ),
            );

        let split_body = div()
            .w_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_row()
            .gap(px(med_gap))
            .child(left_panel)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .min_h_0()
                    .flex()
                    .child(right_panel),
            );

        let body = div()
            .w_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(med_gap))
            .child(name_row)
            .child(split_body);

        Some(
            Modal::new("Group Interface")
                .id("node-group-interface-modal")
                .icon("adjustments")
                .floating(geometry)
                .resizable(true)
                .on_geometry_change({
                    let view = view.clone();
                    move |geometry, _, cx| {
                        view.update(cx, |this, cx| {
                            this.node_group_ui.geometry = Some(geometry);
                            cx.notify();
                        });
                    }
                })
                .on_close({
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.close_node_group_editor(cx);
                        });
                    }
                })
                .child(body)
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }

    fn port_list_row(
        &self,
        group_key: &str,
        port: &GroupPort,
        selected: bool,
        row_h: f32,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let key = port.key;
        let dot_color = to_hsla(socket_type_to_ui(port.ty).color(theme));
        let row_bg = if selected {
            to_hsla(theme.button.active_bg)
        } else {
            gpui::transparent_black()
        };
        let label = port.display_label().to_string();
        let ty_label = port.ty.label();

        div()
            .id(SharedString::from(format!(
                "ng-port-row-{group_key}-{}",
                key.as_str()
            )))
            .w_full()
            .min_h(px(row_h))
            .px(px(6.0))
            .py(px(3.0))
            .rounded(px(theme.frame.radius(FrameTier::Small)))
            .bg(row_bg)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.node_group_ui.selected_port = Some(key);
                    cx.notify();
                });
            })
            .child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded(px(4.0))
                    .bg(dot_color)
                    .flex_shrink_0(),
            )
            .child(
                div().flex_1().min_w_0().overflow_hidden().child(
                    UiText::new(label)
                        .xs()
                        .primary()
                        .nowrap()
                        .truncate()
                        .theme(theme.clone()),
                ),
            )
            .child(
                div().flex_shrink_0().child(
                    UiText::new(ty_label)
                        .xs()
                        .muted()
                        .nowrap()
                        .theme(theme.clone()),
                ),
            )
            .into_any_element()
    }

    fn port_inspector(
        &self,
        group_id: ObjectId,
        group_key: &str,
        port: &GroupPort,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let port_key = port.key;
        let key_str = port.key.as_str();
        let small_gap = theme.frame.gap(FrameTier::Small);
        let dot_color = to_hsla(socket_type_to_ui(port.ty).color(theme));
        let type_options: Vec<DropdownOption> = SocketType::ALL_USER_TYPES
            .iter()
            .map(|ty| DropdownOption::new(ty.as_str(), ty.label()))
            .collect();

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .pb(px(2.0))
            .child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded(px(4.0))
                    .bg(dot_color)
                    .flex_shrink_0(),
            )
            .child(
                UiText::new(if port.dir == SocketDir::In {
                    "Input Socket"
                } else {
                    "Output Socket"
                })
                .sm()
                .semibold()
                .primary()
                .theme(theme.clone()),
            );

        let mut col = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(small_gap))
            .child(header)
            .child(Divider::horizontal().theme(theme.clone()))
            .child(inspector_row(
                "Name",
                TextInput::new(
                    SharedString::from(format!("ng-port-label-{group_key}-{key_str}")),
                    port.label.clone(),
                )
                .compact()
                .placeholder("Socket label")
                .on_change({
                    let view = view.clone();
                    move |next, _, cx| {
                        view.update(cx, |this, cx| {
                            this.mutate_node_group(
                                group_id,
                                true,
                                |data| {
                                    if let Some(p) = data.port_mut(port_key) {
                                        p.label = next;
                                    }
                                },
                                cx,
                            );
                        });
                    }
                })
                .theme(theme.clone())
                .density(density),
                theme,
            ))
            .child(inspector_row(
                "Type",
                Dropdown::new(
                    SharedString::from(format!("ng-port-type-{group_key}-{key_str}")),
                    type_options,
                    Some(SharedString::from(port.ty.as_str())),
                )
                .compact()
                .fill_width()
                .on_select({
                    let view = view.clone();
                    move |selected, _, cx| {
                        let Some(next_ty) = SocketType::parse(selected.as_ref()) else {
                            return;
                        };
                        view.update(cx, |this, cx| {
                            this.mutate_node_group(
                                group_id,
                                false,
                                |data| {
                                    if let Some(p) = data.port_mut(port_key)
                                        && p.ty != next_ty
                                    {
                                        p.ty = next_ty;
                                        p.default_value = GroupPortValue::default_for(next_ty);
                                        if next_ty != SocketType::Number {
                                            p.number.mask = false;
                                        }
                                    }
                                },
                                cx,
                            );
                        });
                    }
                })
                .theme(theme.clone())
                .density(density),
                theme,
            ))
            .child(inspector_row(
                "Description",
                TextInput::new(
                    SharedString::from(format!("ng-port-desc-{group_key}-{key_str}")),
                    port.description.clone(),
                )
                .compact()
                .placeholder("Optional tooltip…")
                .on_change({
                    let view = view.clone();
                    move |next, _, cx| {
                        view.update(cx, |this, cx| {
                            this.mutate_node_group(
                                group_id,
                                true,
                                |data| {
                                    if let Some(p) = data.port_mut(port_key) {
                                        p.description = next;
                                    }
                                },
                                cx,
                            );
                        });
                    }
                })
                .theme(theme.clone())
                .density(density),
                theme,
            ));

        if port.dir == SocketDir::Out {
            col = col.child(
                div().pt(px(2.0)).child(
                    UiText::new("Output sockets publish values wired to Group Output inside the group.")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                ),
            );
            return col.into_any_element();
        }

        match port.ty {
            SocketType::Number => {
                let cfg = port.number.clone();
                let current_val = match port.default_value {
                    GroupPortValue::Number(v) => v,
                    _ => 0.0_f32.clamp(cfg.min, cfg.max.max(cfg.min)),
                };
                let lo = cfg.min.min(cfg.max);
                let hi = cfg.max.max(lo + if cfg.integer { 1.0 } else { 0.001 });
                let default_ctrl = if cfg.integer {
                    NumberInput::new(
                        SharedString::from(format!("ng-port-def-num-{group_key}-{key_str}")),
                        current_val.round(),
                        lo.round()..=hi.round(),
                    )
                    .integer()
                    .step(cfg.step.round().max(1.0))
                } else {
                    NumberInput::new(
                        SharedString::from(format!("ng-port-def-num-{group_key}-{key_str}")),
                        current_val,
                        lo..=hi,
                    )
                    .step(cfg.step)
                    .precision(cfg.precision as usize)
                }
                .fill_width()
                .unit(cfg.unit.clone())
                .on_change({
                    let view = view.clone();
                    move |next, _, cx| {
                        view.update(cx, |this, cx| {
                            this.mutate_node_group(
                                group_id,
                                true,
                                |data| {
                                    if let Some(p) = data.port_mut(port_key) {
                                        let lo = p.number.min;
                                        let hi = p.number.max.max(lo);
                                        p.default_value =
                                            GroupPortValue::Number(next.clamp(lo, hi));
                                    }
                                },
                                cx,
                            );
                        });
                    }
                })
                .theme(theme.clone())
                .density(density);

                col = col
                    .child(inspector_row("Default", default_ctrl, theme))
                    .child(
                        div()
                            .w_full()
                            .pt(px(4.0))
                            .child(Divider::horizontal().theme(theme.clone())),
                    )
                    .child(
                        UiText::new("Constraints")
                            .xs()
                            .semibold()
                            .muted()
                            .theme(theme.clone()),
                    )
                    .child(inspector_row(
                        "Min",
                        NumberInput::new(
                            SharedString::from(format!("ng-port-min-{group_key}-{key_str}")),
                            cfg.min,
                            -1_000_000.0..=1_000_000.0,
                        )
                        .fill_width()
                        .step(1.0)
                        .precision(cfg.precision as usize)
                        .on_change({
                            let view = view.clone();
                            move |next, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.mutate_node_group(
                                        group_id,
                                        true,
                                        |data| {
                                            if let Some(p) = data.port_mut(port_key) {
                                                p.number.min = next;
                                                if p.number.max < next {
                                                    p.number.max = next;
                                                }
                                            }
                                        },
                                        cx,
                                    );
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                        theme,
                    ))
                    .child(inspector_row(
                        "Max",
                        NumberInput::new(
                            SharedString::from(format!("ng-port-max-{group_key}-{key_str}")),
                            cfg.max,
                            -1_000_000.0..=1_000_000.0,
                        )
                        .fill_width()
                        .step(1.0)
                        .precision(cfg.precision as usize)
                        .on_change({
                            let view = view.clone();
                            move |next, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.mutate_node_group(
                                        group_id,
                                        true,
                                        |data| {
                                            if let Some(p) = data.port_mut(port_key) {
                                                p.number.max = next;
                                                if p.number.min > next {
                                                    p.number.min = next;
                                                }
                                            }
                                        },
                                        cx,
                                    );
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                        theme,
                    ))
                    .child(inspector_row(
                        "Step",
                        NumberInput::new(
                            SharedString::from(format!("ng-port-step-{group_key}-{key_str}")),
                            cfg.step,
                            0.001..=10_000.0,
                        )
                        .fill_width()
                        .step(0.1)
                        .precision(3)
                        .on_change({
                            let view = view.clone();
                            move |next, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.mutate_node_group(
                                        group_id,
                                        true,
                                        |data| {
                                            if let Some(p) = data.port_mut(port_key) {
                                                p.number.step = next.max(0.0001);
                                            }
                                        },
                                        cx,
                                    );
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                        theme,
                    ))
                    .child(inspector_row(
                        "Precision",
                        NumberInput::new(
                            SharedString::from(format!("ng-port-prec-{group_key}-{key_str}")),
                            cfg.precision as f32,
                            0.0..=6.0,
                        )
                        .fill_width()
                        .integer()
                        .on_change({
                            let view = view.clone();
                            move |next, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.mutate_node_group(
                                        group_id,
                                        false,
                                        |data| {
                                            if let Some(p) = data.port_mut(port_key) {
                                                p.number.precision =
                                                    next.round().clamp(0.0, 6.0) as u8;
                                            }
                                        },
                                        cx,
                                    );
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                        theme,
                    ))
                    .child(inspector_row(
                        "Unit",
                        TextInput::new(
                            SharedString::from(format!("ng-port-unit-{group_key}-{key_str}")),
                            cfg.unit.clone(),
                        )
                        .compact()
                        .placeholder("px, %, deg…")
                        .on_change({
                            let view = view.clone();
                            move |next, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.mutate_node_group(
                                        group_id,
                                        true,
                                        |data| {
                                            if let Some(p) = data.port_mut(port_key) {
                                                p.number.unit = next;
                                            }
                                        },
                                        cx,
                                    );
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                        theme,
                    ))
                    .child(inspector_row(
                        "Slider",
                        Switch::new(
                            SharedString::from(format!("ng-port-slider-{group_key}-{key_str}")),
                            cfg.slider,
                        )
                        .on_toggle({
                            let view = view.clone();
                            move |checked, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.mutate_node_group(
                                        group_id,
                                        false,
                                        |data| {
                                            if let Some(p) = data.port_mut(port_key) {
                                                p.number.slider = checked;
                                            }
                                        },
                                        cx,
                                    );
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                        theme,
                    ))
                    .child(inspector_row(
                        "Integer",
                        Switch::new(
                            SharedString::from(format!("ng-port-int-{group_key}-{key_str}")),
                            cfg.integer,
                        )
                        .on_toggle({
                            let view = view.clone();
                            move |checked, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.mutate_node_group(
                                        group_id,
                                        false,
                                        |data| {
                                            if let Some(p) = data.port_mut(port_key) {
                                                p.number.integer = checked;
                                            }
                                        },
                                        cx,
                                    );
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                        theme,
                    ))
                    .child(inspector_row(
                        "Mask input",
                        Switch::new(
                            SharedString::from(format!("ng-port-mask-{group_key}-{key_str}")),
                            cfg.mask,
                        )
                        .on_toggle({
                            let view = view.clone();
                            move |checked, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.mutate_node_group(
                                        group_id,
                                        false,
                                        |data| {
                                            if let Some(p) = data.port_mut(port_key) {
                                                p.number.mask = checked;
                                            }
                                        },
                                        cx,
                                    );
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                        theme,
                    ));
            }
            SocketType::Bool => {
                let checked = matches!(port.default_value, GroupPortValue::Bool(true));
                col = col.child(inspector_row(
                    "Default",
                    Switch::new(
                        SharedString::from(format!("ng-port-def-bool-{group_key}-{key_str}")),
                        checked,
                    )
                    .on_toggle({
                        let view = view.clone();
                        move |next, _, cx| {
                            view.update(cx, |this, cx| {
                                this.mutate_node_group(
                                    group_id,
                                    false,
                                    |data| {
                                        if let Some(p) = data.port_mut(port_key) {
                                            p.default_value = GroupPortValue::Bool(next);
                                        }
                                    },
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
                    theme,
                ));
            }
            SocketType::Text => {
                let text = match &port.default_value {
                    GroupPortValue::Text(s) => s.clone(),
                    _ => String::new(),
                };
                col = col.child(inspector_row(
                    "Default",
                    TextInput::new(
                        SharedString::from(format!("ng-port-def-text-{group_key}-{key_str}")),
                        text,
                    )
                    .compact()
                    .placeholder("Default string…")
                    .on_change({
                        let view = view.clone();
                        move |next, _, cx| {
                            view.update(cx, |this, cx| {
                                this.mutate_node_group(
                                    group_id,
                                    true,
                                    |data| {
                                        if let Some(p) = data.port_mut(port_key) {
                                            p.default_value = GroupPortValue::Text(next);
                                        }
                                    },
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
                    theme,
                ));
            }
            SocketType::Color => {
                let rgba = port
                    .default_rgba()
                    .unwrap_or(duckx_core::Rgba::new(1.0, 1.0, 1.0, 1.0));
                col = col.child(inspector_row(
                    "Default",
                    ColorPicker::new(
                        SharedString::from(format!("ng-port-def-color-{group_key}-{key_str}")),
                        ui_color(rgba),
                    )
                    .compact()
                    .show_hex(true)
                    .on_change({
                        let view = view.clone();
                        move |next, _, cx| {
                            view.update(cx, |this, cx| {
                                this.mutate_node_group(
                                    group_id,
                                    true,
                                    |data| {
                                        if let Some(p) = data.port_mut(port_key) {
                                            let c = core_rgba(next);
                                            p.default_value =
                                                GroupPortValue::Color([c.r, c.g, c.b, c.a]);
                                        }
                                    },
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
                    theme,
                ));
            }
            SocketType::Vec2 => {
                let vec = match port.default_value {
                    GroupPortValue::Vec2(v) => v,
                    _ => [0.0, 0.0],
                };
                col = col.child(inspector_row(
                    "Default",
                    VectorInput::new(
                        SharedString::from(format!("ng-port-def-vec2-{group_key}-{key_str}")),
                        vec![vec[0], vec[1]],
                        -100_000.0..=100_000.0,
                    )
                    .fill_width()
                    .axes(["X", "Y"])
                    .step(1.0)
                    .precision(2)
                    .on_change({
                        let view = view.clone();
                        move |vals, _, cx| {
                            if vals.len() < 2 {
                                return;
                            }
                            let next = [vals[0], vals[1]];
                            view.update(cx, |this, cx| {
                                this.mutate_node_group(
                                    group_id,
                                    true,
                                    |data| {
                                        if let Some(p) = data.port_mut(port_key) {
                                            p.default_value = GroupPortValue::Vec2(next);
                                        }
                                    },
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
                    theme,
                ));
            }
            SocketType::Image
            | SocketType::Path
            | SocketType::Object
            | SocketType::Style
            | SocketType::Handle
            | SocketType::Any => {
                col = col.child(
                    div().pt(px(2.0)).child(
                        UiText::new("Connected via socket wire on the node card.")
                            .xs()
                            .muted()
                            .theme(theme.clone()),
                    ),
                );
            }
        }

        col.into_any_element()
    }
}

fn inspector_row(
    label: &'static str,
    control: impl IntoElement,
    theme: &Theme,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(theme.frame.gap(FrameTier::Small)))
        .child(
            div()
                .w(px(LABEL_COL_W))
                .flex_shrink_0()
                .child(UiText::new(label).xs().muted().theme(theme.clone())),
        )
        .child(div().flex_1().min_w_0().child(control))
        .into_any_element()
}
