use super::*;

impl Editor {
    /// Icon button that opens this object's output socket picker.
    ///
    /// Any object `ObjectBar` can include it. Returns `None` when the object
    /// exposes no output sockets. Clicking again while that picker is open closes it.
    pub(crate) fn pull_socket_button(
        &self,
        id: ObjectId,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBarItem> {
        let has_outputs = self
            .session
            .document()
            .object_sockets(id)
            .iter()
            .any(|def| def.dir == SocketDir::Out);
        if !has_outputs {
            return None;
        }
        let open = matches!(
            self.nodes.flow,
            NodeConnectFlow::PickingOutput { source } if source == id
        );
        let view = cx.entity();
        Some(
            ObjectBarItem::icon_button("object-pull-socket", "plug")
                .selected(open)
                .tooltip("Pull Socket")
                .tooltip_description("Choose an output socket to pull a wire")
                .on_click(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.toggle_object_pull_socket(id, cx);
                    });
                })
                .into(),
        )
    }

    /// Opens or closes the output picker for the object behind a Pull Socket button.
    pub(crate) fn toggle_object_pull_socket(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        if matches!(
            self.nodes.flow,
            NodeConnectFlow::PickingOutput { source } if source == id
        ) {
            self.nodes.flow.cancel();
            self.nodes.picker_cursor = None;
            cx.notify();
            return;
        }
        self.open_output_picker(id, None, cx);
    }

    /// Compact follow [`ObjectBar`] for a single selected [`NodeKind::Reroute`] hub.
    pub(crate) fn reroute_bar(
        &self,
        id: ObjectId,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let doc = self.session.document();
        let has_input = doc.connection_to_input(id, SocketKey::INPUT).is_some();
        let has_outputs = doc
            .connections_from(id)
            .iter()
            .any(|(_, conn)| conn.from_socket == SocketKey::OUTPUT);
        let view_rename = cx.entity();
        let view_disc = cx.entity();
        let view_dissolve = cx.entity();
        ObjectBar::empty()
            .id("reroute-object-bar")
            .theme(theme.clone())
            .density(density)
            .section([
                ObjectBarItem::icon_button("reroute-rename", "pencil")
                    .tooltip("Rename Reroute")
                    .on_click(move |window, cx| {
                        view_rename.update(cx, |this, cx| {
                            this.begin_node_name_edit(id, window, cx);
                        });
                    }),
                ObjectBarItem::icon_button("reroute-disconnect-in", "plug-x")
                    .disabled(!has_input)
                    .tooltip("Disconnect Input")
                    .tooltip_description("Detach input wire while keeping all outgoing wires")
                    .on_click(move |_, cx| {
                        view_disc.update(cx, |this, cx| {
                            this.disconnect_socket_wires(id, SocketDir::In, SocketKey::INPUT, cx);
                        });
                    }),
                ObjectBarItem::icon_button("reroute-dissolve", "arrows-join-2")
                    .disabled(!has_input || !has_outputs)
                    .tooltip("Dissolve Reroute")
                    .tooltip_description("Remove hub and reconnect wires directly")
                    .on_click(move |_, cx| {
                        view_dissolve.update(cx, |this, cx| {
                            if this
                                .session
                                .exec(duckx_core::DissolveReroute { id })
                                .is_done()
                            {
                                cx.notify();
                            }
                        });
                    }),
            ])
    }

    /// Fixed top-docked `ObjectBar` when the Node tool (`O`) is active.
    pub(crate) fn node_tool_bar(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBar> {
        if self.session.context().tool() != ToolKind::Node {
            return None;
        }
        let view = cx.entity();
        let get_socket_active = self.nodes.tool_mode == NodeToolMode::GetSocket;
        let active_place_kind = match self.nodes.tool_mode {
            NodeToolMode::Place(kind) => Some(kind),
            _ => None,
        };

        let mut bar = ObjectBar::empty()
            .id("canvas-node-tool-bar")
            .theme(theme.clone())
            .density(density)
            .section([ObjectBarItem::button("node-get-socket", "Pull Socket")
                .icon("plug")
                .selected(get_socket_active)
                .tooltip("Pull Socket — Click a canvas object to pull an output wire")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.nodes.open_category = None;
                            this.nodes.open_subcategory = None;
                            this.nodes.addons_menu_open = false;
                            this.nodes.tool_mode =
                                if this.nodes.tool_mode == NodeToolMode::GetSocket {
                                    NodeToolMode::Idle
                                } else {
                                    NodeToolMode::GetSocket
                                };
                            this.nodes.flow = NodeConnectFlow::Idle;
                            cx.notify();
                        });
                    }
                })]);

        let mut category_items: Vec<ObjectBarItem> = NodeCategory::ALL
            .into_iter()
            .map(|cat| {
                let is_open = self.nodes.open_category == Some(cat);
                let has_active_kind = active_place_kind.is_some_and(|k| k.category() == cat);
                let open_sub = self.nodes.open_subcategory.clone();
                let view_click = view.clone();
                let view_close = view.clone();
                let view_select = view.clone();
                let view_sub = view.clone();
                ObjectBarItem::custom_with(move |bar_theme, bar_density| {
                    let trigger = Button::new(cat.label())
                        .id(ElementId::Name(SharedString::from(format!(
                            "node-cat-{}",
                            cat.as_str()
                        ))))
                        .icon(cat.icon())
                        .small()
                        .selected(is_open || has_active_kind)
                        .tooltip(format!("Browse {} nodes", cat.label()))
                        .theme(bar_theme.clone())
                        .density(bar_density)
                        .on_click(move |_, cx| {
                            view_click.update(cx, |this, cx| {
                                this.nodes.open_category =
                                    if this.nodes.open_category == Some(cat) {
                                        None
                                    } else {
                                        Some(cat)
                                    };
                                this.nodes.addons_menu_open = false;
                                this.nodes.open_subcategory = None;
                                this.nodes.flow = NodeConnectFlow::Idle;
                                this.nodes.output_popover = None;
                                cx.notify();
                            });
                        });

                    let subcats = cat.subcategories();
                    let items: Vec<SubmenuItem> = if subcats.is_empty() {
                        NodeKind::in_category(cat)
                            .map(|kind| {
                                let mut item =
                                    SubmenuItem::action(kind.as_str(), kind.default_title())
                                        .icon(kind.icon())
                                        .tooltip(kind.description())
                                        .selected(active_place_kind == Some(kind));
                                if kind.is_placeholder() {
                                    item = item.shortcut("Soon");
                                }
                                item
                            })
                            .collect()
                    } else {
                        subcats
                            .iter()
                            .map(|sub| {
                                let children: Vec<SubmenuItem> = NodeKind::in_subcategory(*sub)
                                    .map(|kind| {
                                        let mut item = SubmenuItem::action(
                                            kind.as_str(),
                                            kind.default_title(),
                                        )
                                        .icon(kind.icon())
                                        .tooltip(kind.description())
                                        .selected(active_place_kind == Some(kind));
                                        if kind.is_placeholder() {
                                            item = item.shortcut("Soon");
                                        }
                                        item
                                    })
                                    .collect();
                                let sub_selected = active_place_kind
                                    .is_some_and(|k| k.subcategory() == Some(*sub));
                                SubmenuItem::submenu(sub.as_str(), sub.label(), children)
                                    .icon(sub.icon())
                                    .selected(sub_selected)
                            })
                            .collect()
                    };

                    Submenu::new(format!("node-cat-menu-{}", cat.as_str()), items)
                        .trigger(trigger)
                        .open(is_open)
                        .open_submenu(if is_open { open_sub } else { None })
                        .placement(PopoverPlacement::BottomLeft)
                        .width(px(196.0))
                        .submenu_width(px(200.0))
                        .frame_tier(FrameTier::Medium)
                        .compact()
                        .theme(bar_theme.clone())
                        .density(bar_density)
                        .on_submenu_change(move |next, _, cx| {
                            view_sub.update(cx, |this, cx| {
                                if this.nodes.open_category == Some(cat) {
                                    this.nodes.open_subcategory = next;
                                    cx.notify();
                                }
                            });
                        })
                        .on_select(move |id, _, cx| {
                            if let Some(kind) = NodeKind::parse(id.as_ref()) {
                                view_select.update(cx, |this, cx| {
                                    this.nodes.pending_custom_node = None;
                                    this.nodes.tool_mode = NodeToolMode::Place(kind);
                                    this.nodes.open_category = None;
                                    this.nodes.open_subcategory = None;
                                    this.nodes.addons_menu_open = false;
                                    this.nodes.flow = NodeConnectFlow::Idle;
                                    cx.notify();
                                });
                            }
                        })
                        .on_close(move |_, cx| {
                            view_close.update(cx, |this, cx| {
                                if this.nodes.open_category == Some(cat) {
                                    this.nodes.open_category = None;
                                    this.nodes.open_subcategory = None;
                                    cx.notify();
                                }
                            });
                        })
                        .into_any_element()
                })
                .into()
            })
            .collect();

        if !self.ai.plugin_nodes.is_empty() {
            let addons_open = self.nodes.addons_menu_open;
            let active_custom_type_id = if active_place_kind == Some(NodeKind::Custom) {
                self.nodes
                    .pending_custom_node
                    .as_ref()
                    .map(|c| c.type_id.clone())
            } else {
                None
            };
            let active_custom = active_custom_type_id.is_some();
            let open_sub = self.nodes.open_subcategory.clone();
            let schemas = self.ai.plugin_nodes.clone();
            let view_click = view.clone();
            let view_close = view.clone();
            let view_select = view.clone();
            let view_sub = view.clone();
            category_items.push(
                ObjectBarItem::custom_with(move |bar_theme, bar_density| {
                    let trigger = Button::new("Add-ons")
                        .id(ElementId::Name("node-cat-addons".into()))
                        .icon("puzzle")
                        .small()
                        .selected(addons_open || active_custom)
                        .tooltip("Browse installed Python Add-on nodes")
                        .theme(bar_theme.clone())
                        .density(bar_density)
                        .on_click(move |_, cx| {
                            view_click.update(cx, |this, cx| {
                                this.nodes.addons_menu_open = !this.nodes.addons_menu_open;
                                this.nodes.open_category = None;
                                this.nodes.open_subcategory = None;
                                this.nodes.flow = NodeConnectFlow::Idle;
                                this.nodes.output_popover = None;
                                cx.notify();
                            });
                        });

                    let mut grouped: std::collections::BTreeMap<
                        String,
                        Vec<&duckx_services::plugins::PluginNodeSchema>,
                    > = std::collections::BTreeMap::new();
                    for schema in &schemas {
                        let cat_name = {
                            let t = schema.category.trim();
                            if t.is_empty() { "Add-ons" } else { t }
                        };
                        grouped.entry(cat_name.to_string()).or_default().push(schema);
                    }

                    let items: Vec<SubmenuItem> = if grouped.len() == 1 {
                        grouped
                            .into_values()
                            .next()
                            .unwrap_or_default()
                            .into_iter()
                            .map(|schema| {
                                let desc = if schema.description.trim().is_empty() {
                                    schema.plugin_id.clone()
                                } else {
                                    schema.description.clone()
                                };
                                SubmenuItem::action(schema.type_id.clone(), schema.title.clone())
                                    .icon("puzzle")
                                    .tooltip(desc)
                                    .selected(
                                        active_custom_type_id.as_deref()
                                            == Some(schema.type_id.as_str()),
                                    )
                            })
                            .collect()
                    } else {
                        grouped
                            .into_iter()
                            .map(|(cat_label, group_schemas)| {
                                let sub_selected = group_schemas.iter().any(|s| {
                                    active_custom_type_id.as_deref() == Some(s.type_id.as_str())
                                });
                                let children: Vec<SubmenuItem> = group_schemas
                                    .into_iter()
                                    .map(|schema| {
                                        let desc = if schema.description.trim().is_empty() {
                                            schema.plugin_id.clone()
                                        } else {
                                            schema.description.clone()
                                        };
                                        SubmenuItem::action(
                                            schema.type_id.clone(),
                                            schema.title.clone(),
                                        )
                                        .icon("puzzle")
                                        .tooltip(desc)
                                        .selected(
                                            active_custom_type_id.as_deref()
                                                == Some(schema.type_id.as_str()),
                                        )
                                    })
                                    .collect();
                                let sub_id = format!(
                                    "addon-cat-{}",
                                    cat_label.to_ascii_lowercase().replace(' ', "-")
                                );
                                SubmenuItem::submenu(sub_id, cat_label, children)
                                    .icon("puzzle")
                                    .selected(sub_selected)
                            })
                            .collect()
                    };

                    Submenu::new("node-cat-menu-addons", items)
                        .trigger(trigger)
                        .open(addons_open)
                        .open_submenu(if addons_open { open_sub } else { None })
                        .placement(PopoverPlacement::BottomLeft)
                        .width(px(208.0))
                        .submenu_width(px(208.0))
                        .frame_tier(FrameTier::Medium)
                        .compact()
                        .theme(bar_theme.clone())
                        .density(bar_density)
                        .on_submenu_change(move |next, _, cx| {
                            view_sub.update(cx, |this, cx| {
                                if this.nodes.addons_menu_open {
                                    this.nodes.open_subcategory = next;
                                    cx.notify();
                                }
                            });
                        })
                        .on_select(move |id, _, cx| {
                            view_select.update(cx, |this, cx| {
                                if let Some(schema) = this
                                    .ai
                                    .plugin_nodes
                                    .iter()
                                    .find(|n| n.type_id == id.as_ref())
                                    .cloned()
                                {
                                    this.nodes.pending_custom_node =
                                        Some(this.ai.custom_node_data_for_schema(&schema));
                                    this.nodes.tool_mode = NodeToolMode::Place(NodeKind::Custom);
                                    this.nodes.addons_menu_open = false;
                                    this.nodes.open_category = None;
                                    this.nodes.open_subcategory = None;
                                    this.nodes.flow = NodeConnectFlow::Idle;
                                    cx.notify();
                                }
                            });
                        })
                        .on_close(move |_, cx| {
                            view_close.update(cx, |this, cx| {
                                if this.nodes.addons_menu_open {
                                    this.nodes.addons_menu_open = false;
                                    this.nodes.open_subcategory = None;
                                    cx.notify();
                                }
                            });
                        })
                        .into_any_element()
                })
                .into(),
            );
        }

        bar = bar.section(category_items);

        if let Some(kind) = active_place_kind {
            let cancel_view = view.clone();
            let (badge_label, badge_icon) = if kind == NodeKind::Custom
                && let Some(custom) = &self.nodes.pending_custom_node
            {
                (format!("Place: {}", custom.title), "puzzle")
            } else {
                (format!("Place: {}", kind.default_title()), kind.icon())
            };
            let badge: ObjectBarItem = ObjectBarItem::badge(badge_label)
                .icon(badge_icon)
                .into();
            let cancel_btn: ObjectBarItem = ObjectBarItem::icon_button("node-place-cancel", "x")
                .tooltip("Cancel placement (Esc)")
                .on_click(move |_, cx| {
                    cancel_view.update(cx, |this, cx| {
                        this.nodes.tool_mode = NodeToolMode::Idle;
                        this.nodes.pending_custom_node = None;
                        cx.notify();
                    });
                })
                .into();
            bar = bar.section([badge, cancel_btn]);
        }

        Some(bar)
    }
}
