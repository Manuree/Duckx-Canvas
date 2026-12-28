use super::*;

impl Editor {
    /// Bottom-center Node System wire visibility toggle rendered right of the zoom pill.
    pub(crate) fn wire_visibility_zoom_control(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let show_wires = self.themes.show_node_wires;
        Button::icon_square(if show_wires { "route" } else { "route-off" })
            .id("canvas-node-wires")
            .small()
            .selected(show_wires)
            .tooltip(if show_wires {
                "Node wires & sockets shown"
            } else {
                "Node wires & sockets hidden"
            })
            .tooltip_description(if show_wires {
                "Hide node system wires and sockets"
            } else {
                "Show node system wires and sockets"
            })
            .on_click(move |_, cx| {
                view.update(cx, |this, cx| {
                    let next = !this.themes.show_node_wires;
                    this.themes.set_show_node_wires(next);
                    if !next {
                        this.nodes.hovered_wire = None;
                        this.nodes.hovered_wire_cursor = None;
                        this.nodes.wire_cut = None;
                        if matches!(this.drag, Some(super::super::Drag::WireCut { .. })) {
                            this.drag = None;
                        }
                    }
                    cx.notify();
                });
            })
            .theme(theme.clone())
            .density(density)
            .into_any_element()
    }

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
                .on_click(move |window, cx| {
                    let pos = window.mouse_position();
                    view.update(cx, |this, cx| {
                        this.toggle_object_pull_socket(id, Some(pos), cx);
                    });
                })
                .into(),
        )
    }

    /// Opens or closes the output picker for the object behind a Pull Socket button.
    pub(crate) fn toggle_object_pull_socket(
        &mut self,
        id: ObjectId,
        cursor: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            self.nodes.flow,
            NodeConnectFlow::PickingOutput { source } if source == id
        ) {
            self.nodes.flow.cancel();
            self.nodes.picker_cursor = None;
            cx.notify();
            return;
        }
        self.open_output_picker(id, cursor, cx);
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
            let plugin_names: std::collections::HashMap<&str, &str> = self
                .ai
                .installed_plugins
                .iter()
                .map(|p| (p.manifest.id.as_str(), p.manifest.name.as_str()))
                .collect();
            let addon_items = build_addon_submenu_items(
                &self.ai.plugin_nodes,
                &plugin_names,
                active_custom_type_id.as_deref(),
            );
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

                    Submenu::new("node-cat-menu-addons", addon_items.clone())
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

fn parse_addon_category_path(raw: &str) -> Vec<&str> {
    let parts: Vec<&str> = raw
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        vec!["Add-ons"]
    } else {
        parts
    }
}

struct AddonCategoryNode<'a> {
    label: String,
    children: std::collections::BTreeMap<String, AddonCategoryNode<'a>>,
    nodes: Vec<&'a duckx_services::plugins::PluginNodeSchema>,
}

impl<'a> AddonCategoryNode<'a> {
    fn new(label: String) -> Self {
        Self {
            label,
            children: std::collections::BTreeMap::new(),
            nodes: Vec::new(),
        }
    }
}

fn resolved_plugin_name<'a>(
    plugin_id: &'a str,
    plugin_names: &'a std::collections::HashMap<&str, &str>,
) -> &'a str {
    plugin_names
        .get(plugin_id)
        .copied()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(plugin_id)
}

fn addon_node_submenu_item(
    schema: &duckx_services::plugins::PluginNodeSchema,
    plugin_names: &std::collections::HashMap<&str, &str>,
    active_type_id: Option<&str>,
) -> (SubmenuItem, bool) {
    let is_active = active_type_id == Some(schema.type_id.as_str());
    let desc = if schema.description.trim().is_empty() {
        resolved_plugin_name(schema.plugin_id.as_str(), plugin_names).to_string()
    } else {
        schema.description.clone()
    };
    let item = SubmenuItem::action(schema.type_id.clone(), schema.title.clone())
        .icon("puzzle")
        .tooltip(desc)
        .selected(is_active);
    (item, is_active)
}

fn build_direct_node_items(
    mut nodes: Vec<&duckx_services::plugins::PluginNodeSchema>,
    plugin_names: &std::collections::HashMap<&str, &str>,
    active_type_id: Option<&str>,
) -> (Vec<SubmenuItem>, bool) {
    nodes.sort_by(|a, b| {
        a.title
            .to_ascii_lowercase()
            .cmp(&b.title.to_ascii_lowercase())
            .then_with(|| a.type_id.cmp(&b.type_id))
    });

    let distinct_plugins: std::collections::BTreeSet<&str> =
        nodes.iter().map(|s| s.plugin_id.as_str()).collect();
    let mut items = Vec::new();
    let mut has_active = false;

    if distinct_plugins.len() >= 2 {
        let mut by_plugin: std::collections::BTreeMap<
            String,
            (String, Vec<&duckx_services::plugins::PluginNodeSchema>),
        > = std::collections::BTreeMap::new();
        for schema in nodes {
            let label = resolved_plugin_name(schema.plugin_id.as_str(), plugin_names).to_string();
            let key = label.to_ascii_lowercase();
            by_plugin
                .entry(key)
                .or_insert_with(|| (label, Vec::new()))
                .1
                .push(schema);
        }
        for (_, (plugin_label, plugin_nodes)) in by_plugin {
            items.push(SubmenuItem::section(plugin_label));
            for schema in plugin_nodes {
                let (item, is_active) =
                    addon_node_submenu_item(schema, plugin_names, active_type_id);
                has_active |= is_active;
                items.push(item);
            }
        }
    } else {
        for schema in nodes {
            let (item, is_active) = addon_node_submenu_item(schema, plugin_names, active_type_id);
            has_active |= is_active;
            items.push(item);
        }
    }

    (items, has_active)
}

fn build_category_node_items(
    node: AddonCategoryNode<'_>,
    path_prefix: &str,
    plugin_names: &std::collections::HashMap<&str, &str>,
    active_type_id: Option<&str>,
) -> (Vec<SubmenuItem>, bool) {
    let has_children = !node.children.is_empty();
    let has_nodes = !node.nodes.is_empty();
    let mut items = Vec::new();
    let mut has_active = false;

    for (seg_key, child) in node.children {
        let path_key = if path_prefix.is_empty() {
            seg_key
        } else {
            format!("{path_prefix}/{seg_key}")
        };
        let label = child.label.clone();
        let (child_items, child_active) =
            build_category_node_items(child, &path_key, plugin_names, active_type_id);
        has_active |= child_active;
        let sub_id = format!("addon-cat-{path_key}");
        items.push(
            SubmenuItem::submenu(sub_id, label, child_items)
                .icon("folder")
                .selected(child_active),
        );
    }

    if has_children && has_nodes {
        items.push(SubmenuItem::separator());
    }

    if has_nodes {
        let (node_items, nodes_active) =
            build_direct_node_items(node.nodes, plugin_names, active_type_id);
        has_active |= nodes_active;
        items.extend(node_items);
    }

    (items, has_active)
}

fn build_addon_submenu_items(
    schemas: &[duckx_services::plugins::PluginNodeSchema],
    plugin_names: &std::collections::HashMap<&str, &str>,
    active_type_id: Option<&str>,
) -> Vec<SubmenuItem> {
    let mut root = AddonCategoryNode::new(String::new());
    for schema in schemas {
        let segments = parse_addon_category_path(&schema.category);
        let mut cursor = &mut root;
        for seg in segments {
            let key = seg.to_ascii_lowercase();
            cursor = cursor
                .children
                .entry(key)
                .or_insert_with(|| AddonCategoryNode::new(seg.to_string()));
        }
        cursor.nodes.push(schema);
    }

    // Flatten when there is only one flat category from at most one plugin.
    if root.children.len() == 1 {
        let only = root.children.values().next().expect("checked len == 1");
        if only.children.is_empty() {
            let distinct_plugins: std::collections::BTreeSet<&str> =
                only.nodes.iter().map(|s| s.plugin_id.as_str()).collect();
            if distinct_plugins.len() <= 1 {
                let only = root
                    .children
                    .into_values()
                    .next()
                    .expect("checked len == 1");
                return build_direct_node_items(only.nodes, plugin_names, active_type_id).0;
            }
        }
    }

    build_category_node_items(root, "", plugin_names, active_type_id).0
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use duckx_services::plugins::PluginNodeSchema;
    use gpui_duckx::primitives::SubmenuItem;

    use super::{build_addon_submenu_items, parse_addon_category_path};

    fn sample_schema(
        type_id: &str,
        title: &str,
        category: &str,
        plugin_id: &str,
    ) -> PluginNodeSchema {
        PluginNodeSchema {
            type_id: type_id.into(),
            title: title.into(),
            category: category.into(),
            description: String::new(),
            schema_version: 1,
            sockets: Vec::new(),
            param_defs: Vec::new(),
            default_params: serde_json::Value::Null,
            plugin_id: plugin_id.into(),
        }
    }

    #[test]
    fn parse_addon_category_path_trims_and_falls_back() {
        assert_eq!(parse_addon_category_path("Examples"), vec!["Examples"]);
        assert_eq!(
            parse_addon_category_path("Examples/Color"),
            vec!["Examples", "Color"]
        );
        assert_eq!(
            parse_addon_category_path(" AI / Upscale / Anime "),
            vec!["AI", "Upscale", "Anime"]
        );
        assert_eq!(parse_addon_category_path(""), vec!["Add-ons"]);
        assert_eq!(parse_addon_category_path(" / / "), vec!["Add-ons"]);
    }

    #[test]
    fn single_flat_category_from_one_plugin_flattens() {
        let schemas = vec![
            sample_schema("p.a", "Node A", "Examples", "plugin.one"),
            sample_schema("p.b", "Node B", "Examples", "plugin.one"),
        ];
        let names = HashMap::from([("plugin.one", "Plugin One")]);
        let items = build_addon_submenu_items(&schemas, &names, None);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].as_action().unwrap().id.as_ref(), "p.a");
        assert_eq!(items[1].as_action().unwrap().id.as_ref(), "p.b");
        assert!(items[0].as_action().unwrap().submenu.is_empty());
    }

    #[test]
    fn nested_paths_build_unique_ids_and_propagate_selected() {
        let schemas = vec![
            sample_schema("p.palette", "Hello Palette", "Examples/Color", "demo.hello"),
            sample_schema("p.gradient", "Hello Gradient", "Examples/Image", "demo.hello"),
        ];
        let names = HashMap::from([("demo.hello", "Hello Plugin")]);
        let items = build_addon_submenu_items(&schemas, &names, Some("p.gradient"));

        assert_eq!(items.len(), 1);
        let examples = items[0].as_action().unwrap();
        assert_eq!(examples.id.as_ref(), "addon-cat-examples");
        assert_eq!(examples.label.as_ref(), "Examples");
        assert_eq!(examples.icon.as_deref(), Some("folder"));
        assert!(examples.selected);
        assert_eq!(examples.submenu.len(), 2);

        let color = examples.submenu[0].as_action().unwrap();
        assert_eq!(color.id.as_ref(), "addon-cat-examples/color");
        assert!(!color.selected);
        assert_eq!(color.submenu[0].as_action().unwrap().id.as_ref(), "p.palette");

        let image = examples.submenu[1].as_action().unwrap();
        assert_eq!(image.id.as_ref(), "addon-cat-examples/image");
        assert!(image.selected);
        assert!(image.submenu[0].as_action().unwrap().selected);
    }

    #[test]
    fn case_insensitive_categories_merge() {
        let schemas = vec![
            sample_schema("p.a", "Alpha", "AI/Upscale", "plugin.a"),
            sample_schema("p.b", "Beta", "ai/upscale", "plugin.a"),
        ];
        let names = HashMap::from([("plugin.a", "Plugin A")]);
        let items = build_addon_submenu_items(&schemas, &names, None);
        assert_eq!(items.len(), 1);
        let ai = items[0].as_action().unwrap();
        assert_eq!(ai.submenu.len(), 1);
        let upscale = ai.submenu[0].as_action().unwrap();
        assert_eq!(upscale.submenu.len(), 2);
    }

    #[test]
    fn mixed_subcategories_and_direct_nodes_emit_separator() {
        let schemas = vec![
            sample_schema("p.sub", "Sub Node", "AI/Upscale", "plugin.a"),
            sample_schema("p.direct", "Direct Node", "AI", "plugin.a"),
        ];
        let names = HashMap::from([("plugin.a", "Plugin A")]);
        let items = build_addon_submenu_items(&schemas, &names, None);
        let ai = items[0].as_action().unwrap();
        assert_eq!(ai.submenu.len(), 3);
        assert!(!ai.submenu[0].as_action().unwrap().submenu.is_empty());
        assert!(matches!(ai.submenu[1], SubmenuItem::Separator));
        assert_eq!(ai.submenu[2].as_action().unwrap().id.as_ref(), "p.direct");
    }

    #[test]
    fn multiple_plugins_in_same_category_emit_sections() {
        let schemas = vec![
            sample_schema("p.z", "Z Node", "Tools", "plugin.beta"),
            sample_schema("p.a", "A Node", "Tools", "plugin.alpha"),
        ];
        let names = HashMap::from([
            ("plugin.alpha", "Alpha Pack"),
            ("plugin.beta", "Beta Pack"),
        ]);
        let items = build_addon_submenu_items(&schemas, &names, None);
        assert_eq!(items.len(), 1);
        let tools = items[0].as_action().unwrap();
        assert_eq!(tools.submenu.len(), 4);
        assert!(matches!(&tools.submenu[0], SubmenuItem::Section(s) if s.as_ref() == "Alpha Pack"));
        assert_eq!(tools.submenu[1].as_action().unwrap().id.as_ref(), "p.a");
        assert!(matches!(&tools.submenu[2], SubmenuItem::Section(s) if s.as_ref() == "Beta Pack"));
        assert_eq!(tools.submenu[3].as_action().unwrap().id.as_ref(), "p.z");
    }
}
