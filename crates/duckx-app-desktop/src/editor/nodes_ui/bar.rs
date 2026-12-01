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

        let category_items: Vec<ObjectBarItem> = NodeCategory::ALL
            .into_iter()
            .map(|cat| {
                let is_open = self.nodes.open_category == Some(cat);
                let has_active_kind = active_place_kind.is_some_and(|k| k.category() == cat);
                let view_click = view.clone();
                let view_close = view.clone();
                let view_content = view.clone();
                ObjectBarItem::popover_button(format!("node-cat-{}", cat.as_str()), cat.label())
                    .icon(cat.icon())
                    .selected(is_open || has_active_kind)
                    .open(is_open)
                    .placement(PopoverPlacement::BottomLeft)
                    .frame(Frame::medium())
                    .col()
                    .min_width(px(210.0))
                    .tooltip(format!("Browse {} nodes", cat.label()))
                    .on_click(move |_, cx| {
                        view_click.update(cx, |this, cx| {
                            this.nodes.open_category = if this.nodes.open_category == Some(cat) {
                                None
                            } else {
                                Some(cat)
                            };
                            this.nodes.flow = NodeConnectFlow::Idle;
                            this.nodes.output_popover = None;
                            cx.notify();
                        });
                    })
                    .on_close(move |_, cx| {
                        view_close.update(cx, |this, cx| {
                            if this.nodes.open_category == Some(cat) {
                                this.nodes.open_category = None;
                                cx.notify();
                            }
                        });
                    })
                    .content(move |pop_theme, pop_density| {
                        let mut list = Frame::small()
                            .transparent()
                            .col()
                            .fill_width()
                            .theme(pop_theme.clone())
                            .density(pop_density);
                        for kind in NodeKind::in_category(cat) {
                            let trailing = if kind.is_placeholder() { "Soon" } else { "" };
                            let v = view_content.clone();
                            let row = Button::list_row(kind.default_title(), trailing)
                                .id(ElementId::Name(SharedString::from(format!(
                                    "node-pick-{}",
                                    kind.as_str()
                                ))))
                                .icon(kind.icon())
                                .small()
                                .ghost()
                                .selected(active_place_kind == Some(kind))
                                .tooltip(kind.description())
                                .on_click(move |_, cx| {
                                    v.update(cx, |this, cx| {
                                        this.nodes.tool_mode = NodeToolMode::Place(kind);
                                        this.nodes.open_category = None;
                                        this.nodes.flow = NodeConnectFlow::Idle;
                                        cx.notify();
                                    });
                                })
                                .theme(pop_theme.clone())
                                .density(pop_density);
                            list = list.child(row);
                        }
                        list.into_any_element()
                    })
                    .into()
            })
            .collect();

        bar = bar.section(category_items);

        if let Some(kind) = active_place_kind {
            let cancel_view = view.clone();
            let badge: ObjectBarItem =
                ObjectBarItem::badge(format!("Place: {}", kind.default_title()))
                    .icon(kind.icon())
                    .into();
            let cancel_btn: ObjectBarItem = ObjectBarItem::icon_button("node-place-cancel", "x")
                .tooltip("Cancel placement (Esc)")
                .on_click(move |_, cx| {
                    cancel_view.update(cx, |this, cx| {
                        this.nodes.tool_mode = NodeToolMode::Idle;
                        cx.notify();
                    });
                })
                .into();
            bar = bar.section([badge, cancel_btn]);
        }

        Some(bar)
    }
}
